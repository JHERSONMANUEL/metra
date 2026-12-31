//! `IndexedSnapshot`: a budget snapshot with its lookups, built once when it arrives (rows by
//! id, title totals, the gastos generales and pie as shown). The tables keep positions and
//! compare with the row's own id, so building them copies no id.

use std::sync::Arc;

use metra_comun::RecordId;
use rustc_hash::FxHashMap;

use super::model::*;
use crate::search;

/// A snapshot with its lookups, built once when it arrives: rows are found by id without
/// walking the lists, and title totals are ready. Read-only, so the lookups never go stale;
/// it reads as the snapshot itself.
pub struct IndexedSnapshot {
    snapshot: BudgetSnapshot,
    /// The lookups of `snapshot.sheet`, shared with every snapshot that shares the sheet.
    index: Arc<SheetIndex>,
    /// The gastos generales and the pie as shown, computed once here (off the UI thread), not
    /// on every frame; kept from the budget before when what they come from is the same.
    overhead_sheet: Arc<crate::overhead::OverheadSheet>,
    pie: Arc<crate::footer::Footer>,
}

/// Positions of rows by their id using compact `u32` indices (4 bytes/entry, half the RAM of `usize`).
struct Positions(hashbrown::HashTable<u32>);

impl Positions {
    fn new<T>(rows: &[T], id: impl Fn(&T) -> &RecordId) -> Self {
        let mut table = hashbrown::HashTable::with_capacity(rows.len());
        for (at, row) in rows.iter().enumerate() {
            table.insert_unique(id_hash(id(row)), at as u32, |&at| id_hash(id(&rows[at as usize])));
        }
        Self(table)
    }

    #[inline]
    fn get<T>(&self, rows: &[T], id: impl Fn(&T) -> &RecordId, wanted: &RecordId) -> Option<usize> {
        self.0.find(id_hash(wanted), |&at| id(&rows[at as usize]) == wanted).map(|&at| at as usize)
    }
}

/// Rows grouped by an id they share (an ACU row's partida or input), each group in load order,
/// in one flat `u32` list: half the RAM and double the cache-line density of `usize`.
#[derive(Default)]
struct Groups {
    /// Group number by the shared id, compared through the group's first row.
    table: hashbrown::HashTable<u32>,
    first: Vec<u32>,
    /// Group `g` is `order[starts[g]..starts[g + 1]]`.
    starts: Vec<u32>,
    order: Vec<u32>,
}

impl Groups {
    fn new<T>(rows: &[T], key: impl Fn(&T) -> &RecordId) -> Self {
        let est_groups = (rows.len() / 4).max(if rows.is_empty() { 0 } else { 1 });
        let mut table = hashbrown::HashTable::with_capacity(est_groups);
        let mut first: Vec<u32> = Vec::with_capacity(est_groups);
        let mut counts: Vec<u32> = Vec::with_capacity(est_groups);
        let mut group_of: Vec<u32> = Vec::with_capacity(rows.len());
        for (at, row) in rows.iter().enumerate() {
            let id = key(row);
            if let Some(&group) = group_of.last().filter(|_| key(&rows[at - 1]) == id) {
                counts[group as usize] += 1;
                group_of.push(group);
                continue;
            }
            let hash = id_hash(id);
            let group = match table.entry(hash, |&g: &u32| key(&rows[first[g as usize] as usize]) == id, |&g| id_hash(key(&rows[first[g as usize] as usize]))) {
                hashbrown::hash_table::Entry::Occupied(entry) => *entry.get(),
                hashbrown::hash_table::Entry::Vacant(slot) => {
                    let group = first.len() as u32;
                    first.push(at as u32);
                    counts.push(0);
                    slot.insert(group);
                    group
                }
            };
            counts[group as usize] += 1;
            group_of.push(group);
        }
        let mut starts: Vec<u32> = Vec::with_capacity(counts.len() + 1);
        starts.push(0);
        for &count in &counts {
            starts.push(starts[starts.len() - 1] + count);
        }
        let n = counts.len();
        counts.copy_from_slice(&starts[..n]);
        let mut order = vec![0u32; rows.len()];
        for (at, group) in group_of.into_iter().enumerate() {
            let slot = &mut counts[group as usize];
            order[*slot as usize] = at as u32;
            *slot += 1;
        }
        Self { table, first, starts, order }
    }

    /// The positions of the rows whose key is `wanted`, in load order.
    #[inline]
    fn get<T>(&self, rows: &[T], key: impl Fn(&T) -> &RecordId, wanted: &RecordId) -> &[u32] {
        match self.table.find(id_hash(wanted), |&g| key(&rows[self.first[g as usize] as usize]) == wanted) {
            Some(&g) => {
                let g = g as usize;
                &self.order[self.starts[g] as usize..self.starts[g + 1] as usize]
            }
            None => &[],
        }
    }
}

/// Positions of the sheet's rows by id, and its totals.
struct SheetIndex {
    items: Positions,
    inputs: Positions,
    /// Built lazily on first `acu(id)` / `sub(id)` lookup: avoids hashing 29 400+ ACU ids and
    /// allocating ~512 KB on every load/costing pass when callers read through `acus_of` / `subs_of`.
    acus: std::sync::OnceLock<Positions>,
    /// Positions in `subitems` and `subs`, and of each partida's subpartida rows; empty (no
    /// allocation) in a budget without subpartidas.
    subitems: Positions,
    subs: std::sync::OnceLock<Positions>,
    subs_of: Groups,
    /// The code each subpartida is shown and printed with (`sub_codes`), in `subitems` order,
    /// and the subpartidas in code order: empty without subpartidas.
    sub_codes: Vec<String>,
    sub_order: Vec<u32>,
    /// Positions in `subs` of the rows that use each partida or subpartida.
    callers_of: Groups,
    /// Positions in `acus` of each item's rows, in load order.
    acus_of: Groups,
    /// Inputs sharing a name (case and outer spaces aside), the most used first.
    duplicates: Vec<Vec<u32>>,
    /// Each input name (case and outer spaces aside): the input that name links to. Positions
    /// only, compared with the names in `inputs`: no lowercase copy of every name per load.
    named: hashbrown::HashTable<u32>,
    /// Input names folded for search, in `inputs` order; and their positions by key.
    input_keys: Vec<String>,
    folded: hashbrown::HashTable<u32>,
    titles: FxHashMap<compact_str::CompactString, f64>,
    direct: f64,
    /// The widest code as the sheet shows it (`display_code`): its digits and its dots.
    widest_code: (usize, usize),
}

fn key_hash(key: &str) -> u64 {
    use std::hash::BuildHasher;
    rustc_hash::FxBuildHasher.hash_one(key)
}

/// A name with case and outer spaces aside, char by char (no lowercase copy).
fn name_chars(name: &str) -> impl Iterator<Item = char> + '_ {
    name.trim().chars().flat_map(char::to_lowercase)
}

fn name_hash(name: &str) -> u64 {
    use std::hash::Hasher;
    let mut hasher = rustc_hash::FxHasher::default();
    for c in name_chars(name) {
        hasher.write_u32(c as u32);
    }
    hasher.finish()
}

fn same_name(a: &str, b: &str) -> bool {
    name_chars(a).eq(name_chars(b))
}

/// Positions in `keys` by key, each key once; compared with `keys` itself, so nothing is copied.
fn key_table(keys: &[String]) -> hashbrown::HashTable<u32> {
    let mut table = hashbrown::HashTable::with_capacity(keys.len());
    for (at, key) in keys.iter().enumerate() {
        let hash = key_hash(key);
        if let hashbrown::hash_table::Entry::Vacant(slot) = table.entry(hash, |&other: &u32| keys[other as usize] == *key, |&other| key_hash(&keys[other as usize])) {
            slot.insert(at as u32);
        }
    }
    table
}

/// The digits and dots of the widest shown code (`01.10.02` shows as `1.10.2`: 4 digits, 2 dots);
/// a digit counts twice a dot, as it is about twice as wide.
fn widest_code<'a>(codes: impl Iterator<Item = &'a str>) -> (usize, usize) {
    codes
        .map(|code| {
            let mut span = (0usize, 0usize);
            for part in code.split('.') {
                span.0 += part.trim_start_matches('0').len().max(1);
                span.1 += 1;
            }
            (span.0, span.1.saturating_sub(1))
        })
        .max_by_key(|(digits, dots)| digits * 2 + dots)
        .unwrap_or((1, 0))
}

/// The code of each subpartida (in `subitems` order) and the subpartidas in code order. A
/// subpartida takes the code of the first partida of the sheet that uses it, one level more, in
/// the order of that partida's rows (10.1.1 → 10.1.1.1, 10.1.1.2); one used only inside another
/// subpartida goes under that one's code. One nothing uses has no code and goes last, by name.
/// Each subpartida is visited once: a breadth-first walk, no recursion.
fn sub_codes(sheet: &Sheet, subitems: &Positions, subs_of: &Groups) -> (Vec<String>, Vec<u32>) {
    if sheet.subitems.is_empty() {
        return (Vec::new(), Vec::new());
    }
    let mut codes = vec![String::new(); sheet.subitems.len()];
    let mut queue = std::collections::VecDeque::new();
    // The subpartidas `parent` uses that have no code yet take the next ones under `prefix`
    // (worked out only when there is one).
    let place = |parent: &RecordId, prefix: &dyn Fn(&[String]) -> String, codes: &mut Vec<String>, queue: &mut std::collections::VecDeque<usize>| {
        let mut shown: Option<String> = None;
        let mut next = 0;
        for &row in subs_of.get(&sheet.subs, |row| &row.item_id, parent) {
            let Some(at) = subitems.get(&sheet.subitems, |row| &row.id, &sheet.subs[row as usize].sub_id) else {
                continue;
            };
            if !codes[at].is_empty() {
                continue;
            }
            next += 1;
            let prefix = shown.get_or_insert_with(|| prefix(codes));
            codes[at] = format!("{prefix}.{next}");
            queue.push_back(at);
        }
    };
    for item in sheet.items.iter().filter(|item| !item.is_title()) {
        place(&item.id, &|_| crate::format::display_code(&item.code), &mut codes, &mut queue);
    }
    while let Some(at) = queue.pop_front() {
        place(&sheet.subitems[at].id, &|codes| codes[at].clone(), &mut codes, &mut queue);
    }
    let mut order: Vec<u32> = (0..codes.len() as u32).collect();
    // Coded first, by their numbers; then the unused ones, already in name order.
    order.sort_by(|&a, &b| {
        let ca = &codes[a as usize];
        let cb = &codes[b as usize];
        ca.is_empty()
            .cmp(&cb.is_empty())
            .then_with(|| cmp_dotted_code(ca, cb))
            .then(a.cmp(&b))
    });
    (codes, order)
}

#[inline]
fn cmp_dotted_code(a: &str, b: &str) -> std::cmp::Ordering {
    let mut pa = a.split('.').map(|part| part.parse::<u32>().unwrap_or(0));
    let mut pb = b.split('.').map(|part| part.parse::<u32>().unwrap_or(0));
    loop {
        match (pa.next(), pb.next()) {
            (Some(na), Some(nb)) => match na.cmp(&nb) {
                std::cmp::Ordering::Equal => continue,
                ord => return ord,
            },
            (Some(_), None) => return std::cmp::Ordering::Greater,
            (None, Some(_)) => return std::cmp::Ordering::Less,
            (None, None) => return std::cmp::Ordering::Equal,
        }
    }
}

impl IndexedSnapshot {
    pub fn new(snapshot: BudgetSnapshot) -> Self {
        let index = Arc::new(SheetIndex::new(&snapshot.sheet));
        let overhead_sheet = Arc::new(snapshot.overhead.sheet());
        let pie = Arc::new(crate::footer::footer(&snapshot.footer, index.direct, overhead_sheet.total));
        Self { index, overhead_sheet, pie, snapshot }
    }

    /// The gastos generales as shown: codes, months, partials, totals.
    pub fn overhead_sheet(&self) -> &crate::overhead::OverheadSheet {
        &self.overhead_sheet
    }

    /// The pie de presupuesto with its amounts.
    pub fn pie(&self) -> &crate::footer::Footer {
        &self.pie
    }

    /// `snapshot`, the budget after a change to `before`: when the change spared the sheet
    /// (gastos generales, pie, templates), the lookups are `before`'s, not built again.
    pub fn after(before: &IndexedSnapshot, snapshot: BudgetSnapshot) -> Self {
        let index = match Arc::ptr_eq(&before.snapshot.sheet, &snapshot.sheet) {
            true => before.index.clone(),
            false => Arc::new(SheetIndex::new(&snapshot.sheet)),
        };
        let overhead_sheet = match Arc::ptr_eq(&before.snapshot.overhead, &snapshot.overhead) {
            true => before.overhead_sheet.clone(),
            false => Arc::new(snapshot.overhead.sheet()),
        };
        // The pie depends on its lines, the direct cost and the gastos generales' total.
        let same_pie = Arc::ptr_eq(&before.snapshot.footer, &snapshot.footer) && before.index.direct == index.direct && before.overhead_sheet.total == overhead_sheet.total;
        let pie = match same_pie {
            true => before.pie.clone(),
            false => Arc::new(crate::footer::footer(&snapshot.footer, index.direct, overhead_sheet.total)),
        };
        Self { index, overhead_sheet, pie, snapshot }
    }

    /// Whether this and `other` hold the same sheet (not a copy): what `after` relies on.
    pub fn shares_sheet_with(&self, other: &IndexedSnapshot) -> bool {
        Arc::ptr_eq(&self.snapshot.sheet, &other.snapshot.sheet)
    }
}

/// How many ACU rows use each input, by its position in `inputs`.
fn count_uses(sheet: &Sheet, inputs: &Positions) -> Vec<usize> {
    let mut uses = vec![0; sheet.inputs.len()];
    for row in &sheet.acus {
        if let Some(at) = inputs.get(&sheet.inputs, |input| &input.id, &row.input_id) {
            uses[at] += 1;
        }
    }
    uses
}

impl SheetIndex {
    fn new(snapshot: &Sheet) -> Self {
        let (titles, direct) = snapshot.totals();
        let acus_of = Groups::new(&snapshot.acus, |row| &row.item_id);
        let inputs = Positions::new(&snapshot.inputs, |row| &row.id);
        // How many rows use each input: counted only for repeated names (rare), to keep the most used.
        // One position per name; a list only for a name met again (by its first position).
        let names = &snapshot.inputs;
        let mut named: hashbrown::HashTable<u32> = hashbrown::HashTable::with_capacity(names.len());
        let mut repeated: FxHashMap<u32, Vec<u32>> = FxHashMap::default();
        for (at, input) in names.iter().enumerate() {
            let at = at as u32;
            let hash = name_hash(&input.name);
            match named.entry(hash, |&other| same_name(&names[other as usize].name, &input.name), |&other| name_hash(&names[other as usize].name)) {
                hashbrown::hash_table::Entry::Vacant(slot) => {
                    slot.insert(at);
                }
                hashbrown::hash_table::Entry::Occupied(entry) => {
                    let first = *entry.get();
                    repeated.entry(first).or_insert_with(|| vec![first]).push(at);
                }
            }
        }
        let mut duplicates: Vec<Vec<u32>> = Vec::with_capacity(repeated.len());
        if !repeated.is_empty() {
            let counts = count_uses(snapshot, &inputs);
            for (_, mut group) in repeated {
                // In list order (positions were pushed ascending), the most used first: that
                // one is kept when merging, and the one a typed name links to.
                group.sort_by_key(|&at| std::cmp::Reverse(counts[at as usize]));
                let name = &names[group[0] as usize].name;
                if let Some(slot) = named.find_mut(name_hash(name), |&other| same_name(&names[other as usize].name, name)) {
                    *slot = group[0];
                }
                duplicates.push(group);
            }
        }
        duplicates.sort_unstable_by_key(|group| group.iter().copied().min().unwrap_or_default());
        let input_keys: Vec<String> = snapshot.inputs.iter().map(|input| search::fold(&input.name)).collect();
        let subitems = Positions::new(&snapshot.subitems, |row| &row.id);
        let subs_of = Groups::new(&snapshot.subs, |row| &row.item_id);
        let (sub_codes, sub_order) = sub_codes(snapshot, &subitems, &subs_of);
        Self {
            subitems,
            subs: std::sync::OnceLock::new(),
            callers_of: Groups::new(&snapshot.subs, |row| &row.sub_id),
            subs_of,
            sub_codes,
            sub_order,
            named,
            folded: key_table(&input_keys),
            input_keys,
            items: Positions::new(&snapshot.items, |row| &row.id),
            inputs,
            acus: std::sync::OnceLock::new(),
            acus_of,
            duplicates,
            titles,
            direct,
            widest_code: widest_code(snapshot.items.iter().map(|item| item.code.as_str())),
        }
    }
}

impl IndexedSnapshot {
    /// A row of the sheet or a subpartida.
    pub fn item(&self, id: &RecordId) -> Option<&BudgetItem> {
        let items = &self.snapshot.items;
        match self.index.items.get(items, |row| &row.id, id) {
            Some(at) => Some(&items[at]),
            None => self.subitem(id),
        }
    }

    /// Position of a row in `self.items` in O(1), or none if not on the sheet.
    pub fn item_position(&self, id: &RecordId) -> Option<usize> {
        self.index.items.get(&self.snapshot.items, |row| &row.id, id)
    }

    /// The subpartidas in code order, each with its code (empty when no partida uses it).
    pub fn subitems_by_code(&self) -> impl Iterator<Item = (&BudgetItem, &str)> {
        self.index.sub_order.iter().map(|&at| (&self.snapshot.subitems[at as usize], self.index.sub_codes[at as usize].as_str()))
    }

    /// The subpartida at `at` of `subitems_by_code`, with its code.
    pub fn subitem_by_code(&self, at: usize) -> Option<(&BudgetItem, &str)> {
        let &index = self.index.sub_order.get(at)?;
        let index = index as usize;
        Some((&self.snapshot.subitems[index], self.index.sub_codes[index].as_str()))
    }

    /// The subpartida rows that use `sub` (a partida or subpartida), in load order.
    pub fn sub_callers(&self, sub: &RecordId) -> impl Iterator<Item = &SubRow> + use<'_> {
        let rows = &self.snapshot.subs;
        self.index.callers_of.get(rows, |row| &row.sub_id, sub).iter().map(move |&at| &rows[at as usize])
    }

    /// The code a subpartida is shown with (`sub_codes`): empty when no partida uses it.
    pub fn subitem_code(&self, id: &RecordId) -> &str {
        self.index.subitems.get(&self.snapshot.subitems, |row| &row.id, id).map_or("", |at| self.index.sub_codes[at].as_str())
    }

    /// A partida used only inside others.
    pub fn subitem(&self, id: &RecordId) -> Option<&BudgetItem> {
        let rows = &self.snapshot.subitems;
        self.index.subitems.get(rows, |row| &row.id, id).map(|at| &rows[at])
    }

    pub fn sub(&self, id: &RecordId) -> Option<&SubRow> {
        let rows = &self.snapshot.subs;
        let table = self.index.subs.get_or_init(|| Positions::new(rows, |row| &row.id));
        table.get(rows, |row| &row.id, id).map(|at| &rows[at])
    }

    /// The subpartidas an item's ACU uses, in load order.
    pub fn sub_rows(&self, item: &RecordId) -> impl Iterator<Item = &SubRow> + use<'_> {
        let rows = &self.snapshot.subs;
        self.index.subs_of.get(rows, |row| &row.item_id, item).iter().map(move |&at| &rows[at as usize])
    }

    pub fn input(&self, id: &RecordId) -> Option<&ProjectInput> {
        self.input_at(id).map(|at| &self.snapshot.inputs[at])
    }

    /// The position of an input in `inputs`: for dense per-input lists instead of maps by id.
    pub fn input_at(&self, id: &RecordId) -> Option<usize> {
        self.index.inputs.get(&self.snapshot.inputs, |row| &row.id, id)
    }

    pub fn acu(&self, id: &RecordId) -> Option<&AcuRow> {
        let rows = &self.snapshot.acus;
        let table = self.index.acus.get_or_init(|| Positions::new(rows, |row| &row.id));
        table.get(rows, |row| &row.id, id).map(|at| &rows[at])
    }

    /// The ACU rows of an item.
    pub fn acu_rows(&self, item: &RecordId) -> impl Iterator<Item = &AcuRow> + use<'_> {
        let rows = &self.snapshot.acus;
        self.index.acus_of.get(rows, |row| &row.item_id, item).iter().map(move |&at| &rows[at as usize])
    }

    /// The row of an item's ACU that uses an input: an input appears once per partida.
    pub fn acu_row_of(&self, item: &RecordId, input: &RecordId) -> Option<&AcuRow> {
        self.acu_rows(item).find(|row| row.input_id == *input)
    }

    /// The input of this project with this name, whatever the case or outer spaces.
    pub fn input_named(&self, name: &str) -> Option<&ProjectInput> {
        let inputs = &self.snapshot.inputs;
        self.index.named.find(name_hash(name), |&at| same_name(&inputs[at as usize].name, name)).map(|&at| &inputs[at as usize])
    }

    /// This project's inputs that match what is typed, best first (names folded at load).
    pub fn search_inputs(&self, query: &search::Query, limit: usize) -> Vec<&ProjectInput> {
        search::top(self.index.input_keys.iter().map(String::as_str).zip(&self.snapshot.inputs), query, limit)
    }

    /// The folded name (`search::fold`) of the input at `at` in `inputs`: folded once per
    /// budget, so a search on screen compares texts and folds nothing per frame.
    pub fn input_key(&self, at: usize) -> &str {
        &self.index.input_keys[at]
    }

    /// Whether an input of this project has this folded name (`search::fold`).
    pub fn has_input_key(&self, folded: &str) -> bool {
        let keys = &self.index.input_keys;
        self.index.folded.find(key_hash(folded), |&at| keys[at as usize] == folded).is_some()
    }

    /// Groups of inputs that share a name; the first of each is the one kept when merging.
    pub fn duplicate_inputs(&self) -> Vec<Vec<&ProjectInput>> {
        self.index.duplicates.iter().map(|group| group.iter().map(|&at| &self.snapshot.inputs[at as usize]).collect()).collect()
    }

    /// Sum of the items below the title with this code.
    pub fn title_total(&self, code: &str) -> f64 {
        self.index.titles.get(code).copied().unwrap_or_default()
    }

    /// Cost of every item of the budget.
    pub fn direct_cost(&self) -> f64 {
        self.index.direct
    }

    /// The digits and dots of the widest code the sheet shows: what its «Ítem» column must hold.
    /// Found once with the index, off the UI thread; the sheet only reads it.
    pub fn widest_code(&self) -> (usize, usize) {
        self.index.widest_code
    }
}

impl std::ops::Deref for IndexedSnapshot {
    type Target = BudgetSnapshot;

    fn deref(&self) -> &BudgetSnapshot {
        &self.snapshot
    }
}

#[cfg(test)]
mod widest_code_tests {
    use super::*;

    #[test]
    fn the_widest_code_is_counted_as_shown() {
        assert_eq!(widest_code([].into_iter()), (1, 0), "an empty sheet still holds one digit");
        assert_eq!(widest_code(["01", "01.10.02", "02.01"].into_iter()), (4, 2), "1.10.2");
        assert_eq!(widest_code(["01.01.01.01", "12.10"].into_iter()), (4, 3), "deeper beats longer numbers");
    }
}
