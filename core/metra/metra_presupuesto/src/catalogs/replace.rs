//! «Reemplazar» and Optimizar BD: catalog entries replaced by another one in every project of the
//! database (a name written twice, «concrto 210» for «concreto 210»). What used them uses the
//! other one, and they leave. Planned here from one read, done in one transaction: inputs join
//! the other's copy in each project (their ACU rows add up), partidas take its name and unit,
//! a unit's inputs and partidas move to the other unit (or join their twin already there).

use metra_comun::{
    DbError, RecordId, Uuid,
    db::Conn,
    rule::{Rule, Thing},
    texto,
};
use rustc_hash::FxHashMap;
use serde::Deserialize;

use super::CatalogList;
use crate::change::check_id;

/// Entries that join `to`: what used them uses it.
#[derive(Clone, Debug, PartialEq)]
struct Join {
    to: RecordId,
    from: Vec<RecordId>,
}

/// An entry that only changes unit (no twin under the new one).
#[derive(Clone, Debug, PartialEq)]
struct Move {
    id: RecordId,
    unit: RecordId,
}

/// A catalog entry of a unit that leaves, as read: its name (as compared) and type.
#[derive(Clone, Debug, Deserialize)]
struct Named {
    id: RecordId,
    key: String,
    kind: Option<RecordId>,
    unit: Option<RecordId>,
}

#[derive(Deserialize)]
struct OwnInput {
    id: RecordId,
    project: RecordId,
    input: RecordId,
}

#[derive(Deserialize)]
struct AcuMove {
    src: RecordId,
    quantity: f64,
    crew_size: f64,
    waste: Option<f64>,
}

#[derive(Deserialize)]
struct ExistingAcu {
    id: RecordId,
    quantity: f64,
    crew_size: f64,
    waste: Option<f64>,
}

#[derive(Deserialize)]
struct ItemYield {
    hours: f64,
    productivity: f64,
}

#[derive(Deserialize)]
struct TargetItem {
    name: String,
    unit: Option<String>,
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
pub(super) async fn replace(connection: &Conn, list: CatalogList, from: Vec<RecordId>, to: RecordId) -> Result<usize, DbError> {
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
    let name: Option<String> = connection
        .sql(format!("SELECT name FROM {table} WHERE id = :to"))
        .bind("to", &to)
        .one()
        .await?;
    let Some(unit_name) = name else {
        return Err(Rule::Gone(thing).into());
    };
    let plan = match list {
        CatalogList::Inputs => Plan { joins: vec![Join { to, from: from.clone() }], ..Plan::default() },
        CatalogList::Items => Plan { item_joins: vec![Join { to, from: from.clone() }], ..Plan::default() },
        _ => {
            let mut all_units = from.clone();
            all_units.push(to.clone());
            let inputs: Vec<Named> = connection
                .sql("SELECT id, key, input_type AS kind, unit FROM input WHERE unit IN (SELECT value FROM json_each(:units))")
                .bind_json("units", &all_units)
                .all()
                .await?;
            let items: Vec<Named> = connection
                .sql("SELECT id, key, NULL AS kind, unit FROM item WHERE unit IN (SELECT value FROM json_each(:units))")
                .bind_json("units", &all_units)
                .all()
                .await?;
            let (joins, moves) = unit_plan(&inputs, &to);
            let (item_joins, item_moves) = unit_plan(&items, &to);
            Plan { joins, moves, item_joins, item_moves }
        }
    };
    let units = if list == CatalogList::Units { from } else { Vec::new() };

    connection
        .tx(async |conn| {
            let join_from: Vec<RecordId> = plan.joins.iter().flat_map(|j| j.from.iter().cloned()).collect();
            if !plan.joins.is_empty() {
                let join_to: Vec<RecordId> = plan.joins.iter().map(|j| j.to.clone()).collect();
                let owns: Vec<OwnInput> = conn
                    .sql("SELECT id, project, input FROM project_input WHERE input IN (SELECT value FROM json_each(:ids))")
                    .bind_json("ids", &join_from)
                    .all()
                    .await?;
                let kept: Vec<OwnInput> = conn
                    .sql("SELECT id, project, input FROM project_input WHERE input IN (SELECT value FROM json_each(:ids))")
                    .bind_json("ids", &join_to)
                    .all()
                    .await?;
                join_inputs(conn, &plan.joins, &owns, &kept).await?;
                // An entry without an index takes the first one of those it absorbs: the polinómica keeps it.
                for join in &plan.joins {
                    let has_iu: Option<String> = conn.sql("SELECT iu FROM input WHERE id = :id").bind("id", &join.to).one::<Option<String>>().await?.flatten();
                    if has_iu.is_none() {
                        let inherited: Option<String> = conn
                            .sql("SELECT iu FROM input WHERE id IN (SELECT value FROM json_each(:from)) AND iu IS NOT NULL LIMIT 1")
                            .bind_json("from", &join.from)
                            .one()
                            .await?;
                        if let Some(iu) = inherited {
                            conn.sql("UPDATE input SET iu = :iu WHERE id = :id")
                                .bind("iu", &iu)
                                .bind("id", &join.to)
                                .run()
                                .await?;
                        }
                    }
                }
                conn.sql("DELETE FROM input WHERE id IN (SELECT value FROM json_each(:ids))")
                    .bind_json("ids", &join_from)
                    .run()
                    .await?;
            }
            for mv in &plan.moves {
                conn.sql("UPDATE input SET unit = :unit WHERE id = :id")
                    .bind("unit", &mv.unit)
                    .bind("id", &mv.id)
                    .run()
                    .await?;
            }

            // Each partida of a project takes the name and unit of the entry it now is.
            let item_from: Vec<RecordId> = plan.item_joins.iter().flat_map(|j| j.from.iter().cloned()).collect();
            if !plan.item_joins.is_empty() {
                for join in &plan.item_joins {
                    if let Some(target) = conn
                        .sql("SELECT i.name, u.name AS unit FROM item i LEFT JOIN unit u ON u.id = i.unit WHERE i.id = :to")
                        .bind("to", &join.to)
                        .one::<TargetItem>()
                        .await?
                    {
                        let key = texto::key(&target.name);
                        conn.sql(
                            "UPDATE project_item SET catalog = :to, item = :name, key = :key, unit = :unit \
                             WHERE catalog IN (SELECT value FROM json_each(:from))",
                        )
                        .bind("to", &join.to)
                        .bind("name", &target.name)
                        .bind("key", &key)
                        .bind("unit", target.unit.as_deref())
                        .bind_json("from", &join.from)
                        .run()
                        .await?;
                    }
                }
                conn.sql("DELETE FROM item WHERE id IN (SELECT value FROM json_each(:ids))")
                    .bind_json("ids", &item_from)
                    .run()
                    .await?;
            }
            for mv in &plan.item_moves {
                conn.sql("UPDATE item SET unit = :unit WHERE id = :id")
                    .bind("unit", &mv.unit)
                    .bind("id", &mv.id)
                    .run()
                    .await?;
            }

            if !units.is_empty() {
                let old_names: Vec<String> = conn
                    .sql("SELECT name FROM unit WHERE id IN (SELECT value FROM json_each(:units))")
                    .bind_json("units", &units)
                    .all()
                    .await?;
                // Planned outside this transaction: an entry saved meanwhile in a leaving unit stops it.
                let still_in_input = conn
                    .sql("SELECT 1 FROM input WHERE unit IN (SELECT value FROM json_each(:units)) LIMIT 1")
                    .bind_json("units", &units)
                    .exists()
                    .await?;
                let still_in_item = conn
                    .sql("SELECT 1 FROM item WHERE unit IN (SELECT value FROM json_each(:units)) LIMIT 1")
                    .bind_json("units", &units)
                    .exists()
                    .await?;
                if still_in_input || still_in_item {
                    return Err(Rule::CatalogChangedDuringReplace.into());
                }
                if !old_names.is_empty() {
                    conn.sql("UPDATE project_item SET unit = :unit_name WHERE unit IN (SELECT value FROM json_each(:old_names))")
                        .bind("unit_name", &unit_name)
                        .bind_json("old_names", &old_names)
                        .run()
                        .await?;
                    conn.sql("UPDATE project_overhead SET unit = :unit_name WHERE unit IN (SELECT value FROM json_each(:old_names))")
                        .bind("unit_name", &unit_name)
                        .bind_json("old_names", &old_names)
                        .run()
                        .await?;
                }
                conn.sql("DELETE FROM unit WHERE id IN (SELECT value FROM json_each(:units))")
                    .bind_json("units", &units)
                    .run()
                    .await?;
            }

            Ok(join_from.len() + item_from.len() + units.len())
        })
        .await
}

/// Joins catalog inputs into their replacement in every project: the copy of `to` stays (or the
/// first copy of a `from` becomes it, keeping its price) and the ACU rows of the others add up
/// into it (`join_acu_row`).
async fn join_inputs(conn: &Conn, joins: &[Join], owns: &[OwnInput], kept: &[OwnInput]) -> Result<(), DbError> {
    for join in joins {
        let mut by_project: rustc_hash::FxHashMap<&RecordId, Vec<&RecordId>> = rustc_hash::FxHashMap::default();
        for own in owns {
            if join.from.contains(&own.input) {
                by_project.entry(&own.project).or_default().push(&own.id);
            }
        }
        if by_project.is_empty() {
            continue;
        }
        let theirs: rustc_hash::FxHashMap<&RecordId, &RecordId> = kept
            .iter()
            .filter(|own| own.input == join.to)
            .map(|own| (&own.project, &own.id))
            .collect();
        for (project, here) in by_project {
            let found = theirs.get(project).copied();
            let keep = found.unwrap_or(here[0]);
            if found.is_none() {
                conn.sql("UPDATE project_input SET input = :to WHERE id = :keep")
                    .bind("to", &join.to)
                    .bind("keep", keep)
                    .run()
                    .await?;
            }
            for &drop_id in &here {
                if drop_id != keep {
                    let rows: Vec<AcuMove> = conn
                        .sql("SELECT src, quantity, crew_size, waste FROM project_acu WHERE dst = :drop")
                        .bind("drop", drop_id)
                        .all()
                        .await?;
                    for row in rows {
                        join_acu_row(conn, &row.src, keep, row.quantity, row.crew_size, row.waste).await?;
                    }
                    conn.sql("DELETE FROM project_acu WHERE dst = :drop").bind("drop", drop_id).run().await?;
                    conn.sql("DELETE FROM project_input WHERE id = :drop").bind("drop", drop_id).run().await?;
                }
            }
        }
    }
    Ok(())
}

/// Moves one ACU row onto `input` of `item`: inserts it if the partida does not use `input` yet,
/// otherwise adds both amounts so the cost stays the sum of both.
async fn join_acu_row(conn: &Conn, item: &RecordId, input: &RecordId, quantity: f64, crew: f64, waste: Option<f64>) -> Result<(), DbError> {
    let existing: Option<ExistingAcu> = conn
        .sql("SELECT id, quantity, crew_size, waste FROM project_acu WHERE src = :item AND dst = :input LIMIT 1")
        .bind("item", item)
        .bind("input", input)
        .one()
        .await?;
    let Some(row) = existing else {
        let id = RecordId::new("project_acu", Uuid::new_v4().to_string());
        conn.sql("INSERT INTO project_acu(id, src, dst, quantity, crew_size, waste) VALUES (:id, :src, :dst, :quantity, :crew, :waste)")
            .bind("id", &id)
            .bind("src", item)
            .bind("dst", input)
            .bind("quantity", quantity)
            .bind("crew", crew)
            .bind("waste", waste)
            .run()
            .await?;
        return Ok(());
    };
    // A %mo row is a share of the labor: only its percentage counts.
    let unit: Option<String> = conn
        .sql(
            "SELECT u.name FROM project_input pi \
             JOIN input i ON i.id = pi.input \
             JOIN unit u ON u.id = i.unit \
             WHERE pi.id = :input LIMIT 1",
        )
        .bind("input", input)
        .one()
        .await?;
    if unit.as_deref().map(str::trim) == Some("%mo") {
        conn.sql("UPDATE project_acu SET quantity = :quantity WHERE id = :id")
            .bind("quantity", row.quantity + quantity)
            .bind("id", &row.id)
            .run()
            .await?;
        return Ok(());
    }
    // Amount per unit of the partida: a crew yields crew × hours / productivity (nothing without
    // a yield), any other row its quantity. Both rows of the same kind add up as they are.
    let kept_crew = row.crew_size > 0.0;
    let added_crew = crew > 0.0;
    let item_yield = conn
        .sql("SELECT ifnull(hours_per_day, 8.0) AS hours, productivity FROM project_item WHERE id = :item")
        .bind("item", item)
        .one::<ItemYield>()
        .await?
        .unwrap_or(ItemYield { hours: 8.0, productivity: 0.0 });
    let per_crew = if kept_crew == added_crew {
        1.0
    } else if item_yield.hours > 0.0 && item_yield.productivity > 0.0 {
        item_yield.hours / item_yield.productivity
    } else {
        0.0
    };
    let kept_amt = if kept_crew { row.crew_size * per_crew } else { row.quantity };
    let added_amt = if added_crew { crew * per_crew } else { quantity };
    let total = kept_amt + added_amt;
    // The waste is weighted by amount, so the cost stays the same.
    let joined_waste = if total > 0.0 {
        Some((kept_amt * row.waste.unwrap_or(0.0) + added_amt * waste.unwrap_or(0.0)) / total)
    } else {
        row.waste
    };
    let (new_quantity, new_crew) = if kept_crew == added_crew {
        (row.quantity + quantity, row.crew_size + crew)
    } else if per_crew > 0.0 {
        // A crew and a quantity: one crew yielding both amounts at this partida's yield.
        (total, total / per_crew)
    } else {
        // Without a yield the crew costs nothing: the quantity is all the cost.
        (total, 0.0)
    };
    conn.sql("UPDATE project_acu SET quantity = :quantity, crew_size = :crew, waste = :waste WHERE id = :id")
        .bind("quantity", new_quantity)
        .bind("crew", new_crew)
        .bind("waste", joined_waste)
        .bind("id", &row.id)
        .run()
        .await?;
    Ok(())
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
