//! «Reemplazar» and Optimizar BD: catalog entries replaced by another one in every project of the
//! database (a name written twice, «concrto 210» for «concreto 210»). What used them uses the
//! other one, and they leave. Planned here from one read, done in one transaction
//! (`replace.surql`): inputs join the other's copy in each project (their ACU rows add up),
//! partidas take its name and unit, a unit's inputs and partidas move to the other unit (or join
//! their twin already there).

use crate::comun::RecordId;
use rustc_hash::FxHashMap;
use surrealdb::types::SurrealValue;
use surrealdb::{Surreal, engine::any::Any};

use super::CatalogList;
use crate::comun::{
    DbError,
    error::checked,
    rule::{Rule, Thing},
};
use crate::presupuesto::change::check_id;

/// Entries that join `to`: what used them uses it.
#[derive(Clone, Debug, PartialEq, SurrealValue)]
struct Join {
    to: RecordId,
    from: Vec<RecordId>,
}

/// An entry that only changes unit (no twin under the new one).
#[derive(Clone, Debug, PartialEq, SurrealValue)]
struct Move {
    id: RecordId,
    unit: RecordId,
}

/// A catalog entry of a unit that leaves, as read: its name (as compared) and type.
#[derive(Clone, Debug, SurrealValue)]
struct Named {
    id: RecordId,
    key: String,
    kind: Option<RecordId>,
    unit: Option<RecordId>,
}

/// What one transaction does.
#[derive(Debug, Default, PartialEq)]
struct Plan {
    joins: Vec<Join>,
    moves: Vec<Move>,
    item_joins: Vec<Join>,
    item_moves: Vec<Move>,
}

/// Replaces `from` by `to` in every project; returns how many entries left.
pub(super) async fn replace(connection: &Surreal<Any>, list: CatalogList, from: Vec<RecordId>, to: RecordId) -> Result<usize, DbError> {
    let thing = match list {
        CatalogList::Inputs => Thing::Input,
        CatalogList::Items => Thing::Item,
        CatalogList::Units => Thing::Unit,
        CatalogList::Indices | CatalogList::Bars => return Err(Rule::NotReplaceable.into()),
    };
    let table = list.table();
    check_id(Some(&to), table)?;
    let from: Vec<RecordId> = from.into_iter().filter(|id| *id != to).collect();
    if from.is_empty() {
        return Err(Rule::ReplaceSame.into());
    }
    from.iter().try_for_each(|id| check_id(Some(id), table))?;
    // The one that stays, and for a unit what its inputs and partidas would collide with.
    let mut read = checked(
        connection
            .query(
                "SELECT VALUE name FROM ONLY $to;
                 IF $units { SELECT id, key, input_type AS kind, unit FROM input WHERE unit IN $from OR unit = $to } ELSE { [] };
                 IF $units { SELECT id, key, NONE AS kind, unit FROM item WHERE unit IN $from OR unit = $to } ELSE { [] };",
            )
            .bind(("to", to.clone()))
            .bind(("from", from.clone()))
            .bind(("units", list == CatalogList::Units))
            .await?,
    )?;
    let name: Option<String> = read.take(0)?;
    let Some(name) = name else {
        return Err(Rule::Gone(thing).into());
    };
    let plan = match list {
        CatalogList::Inputs => Plan { joins: vec![Join { to, from: from.clone() }], ..Plan::default() },
        CatalogList::Items => Plan { item_joins: vec![Join { to, from: from.clone() }], ..Plan::default() },
        _ => {
            let inputs: Vec<Named> = read.take(1)?;
            let items: Vec<Named> = read.take(2)?;
            let (joins, moves) = unit_plan(&inputs, &to);
            let (item_joins, item_moves) = unit_plan(&items, &to);
            Plan { joins, moves, item_joins, item_moves }
        }
    };
    let units = if list == CatalogList::Units { from.clone() } else { Vec::new() };
    let mut response = checked(
        connection
            .query(format!("BEGIN TRANSACTION;\n{}\nCOMMIT TRANSACTION;", include_str!("replace.surql")))
            .bind(("joins", plan.joins))
            .bind(("moves", plan.moves))
            .bind(("item_joins", plan.item_joins))
            .bind(("item_moves", plan.item_moves))
            .bind(("units", units))
            .bind(("unit_name", name))
            .await?,
    )?;
    // The count is what the body returns last, before the COMMIT.
    let last = response.num_statements() - 2;
    let left: Option<usize> = response.take(last)?;
    Ok(left.unwrap_or(0))
}

/// An entry's name and type: what makes two entries the same under one unit.
type Key<'a> = (&'a str, Option<&'a RecordId>);

/// The entries of a unit that leaves for `to`: each name (and type) joins its twin already under
/// `to`; without one, the first moves to `to` and any other with that name joins it (two units
/// that become one would otherwise hold the same entry twice).
fn unit_plan(entries: &[Named], to: &RecordId) -> (Vec<Join>, Vec<Move>) {
    let twins: FxHashMap<Key, &RecordId> = entries.iter().filter(|entry| entry.unit.as_ref() == Some(to)).map(|entry| ((entry.key.as_str(), entry.kind.as_ref()), &entry.id)).collect();
    // In the order first met; `at` finds a key's group without a pass over the groups.
    let mut groups: Vec<(Key, Vec<&RecordId>)> = Vec::new();
    let mut at: FxHashMap<Key, usize> = FxHashMap::default();
    for entry in entries.iter().filter(|entry| entry.unit.as_ref() != Some(to)) {
        let key = (entry.key.as_str(), entry.kind.as_ref());
        match at.get(&key) {
            Some(&group) => groups[group].1.push(&entry.id),
            None => {
                at.insert(key, groups.len());
                groups.push((key, vec![&entry.id]));
            }
        }
    }
    let (mut joins, mut moves) = (Vec::new(), Vec::new());
    for (key, ids) in groups {
        match twins.get(&key) {
            Some(&twin) => joins.push(Join { to: twin.clone(), from: ids.into_iter().cloned().collect() }),
            None => {
                let (first, rest) = ids.split_first().expect("a group has its first entry");
                moves.push(Move { id: (*first).clone(), unit: to.clone() });
                if !rest.is_empty() {
                    joins.push(Join { to: (*first).clone(), from: rest.iter().map(|id| (*id).clone()).collect() });
                }
            }
        }
    }
    (joins, moves)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id(table: &str, key: &str) -> RecordId {
        RecordId::new(table, key)
    }

    fn named(key: &str, name: &str, kind: &str, unit: &str) -> Named {
        Named { id: id("input", key), key: name.into(), kind: Some(id("input_type", kind)), unit: Some(id("unit", unit)) }
    }

    #[test]
    fn a_unit_that_leaves_moves_its_entries_or_joins_their_twins() {
        let to = id("unit", "m3");
        let entries = [
            named("a", "concreto", "material", "M3"),
            named("b", "concreto", "material", "m3"),
            named("c", "arena", "material", "M3"),
            named("d", "arena", "material", "mt3"),
            named("e", "arena", "labor", "M3"),
        ];
        let (joins, moves) = unit_plan(&entries, &to);
        // Concrete already exists under m3: it joins it.
        assert!(joins.contains(&Join { to: id("input", "b"), from: vec![id("input", "a")] }));
        // Sand has no twin: the first moves, the other with its name and type joins it.
        assert!(moves.contains(&Move { id: id("input", "c"), unit: to.clone() }));
        assert!(joins.contains(&Join { to: id("input", "c"), from: vec![id("input", "d")] }));
        // Another type is another entry.
        assert!(moves.contains(&Move { id: id("input", "e"), unit: to }));
        assert_eq!((joins.len(), moves.len()), (2, 2));
    }
}
