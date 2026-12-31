//! Shared transactional helpers for `BudgetChange` mutations: catalog lookup/creation,
//! hierarchy code shifting (`close_gap`, `shift_down`, `save_and_place_item`), input cleanup
//! (`release_inputs`), ACU row merging (`join_acu_row`), and recursive ACU/subpartida copy
//! (`copy_into`, `reachable_subs`).

use std::collections::VecDeque;

use metra_comun::{
    DbError, RecordId, Uuid,
    db::Conn,
    rule::{Field, Rule, Thing},
    texto,
};
use rustc_hash::{FxHashMap, FxHashSet};
use serde::Deserialize;

use crate::ItemKind;

/// Ensures `project` still exists (`Rule::Gone(Thing::Project)` if deleted in another session).
pub(super) async fn check_project(conn: &Conn, project: &RecordId) -> Result<(), DbError> {
    if !conn.sql("SELECT 1 FROM projects WHERE id = :project").bind("project", project).exists().await? {
        return Err(Rule::Gone(Thing::Project).into());
    }
    Ok(())
}

/// Ensures `kind` is an existing `input_type` (`Rule::PickInputType` otherwise).
pub(super) async fn check_input_type(conn: &Conn, kind: &RecordId) -> Result<(), DbError> {
    if !conn.sql("SELECT 1 FROM input_type WHERE id = :id").bind("id", kind).exists().await? {
        return Err(Rule::PickInputType.into());
    }
    Ok(())
}

/// The catalog unit with this name (trimmed, lowercase), created on first use; `None` if blank.
pub(super) async fn catalog_unit(conn: &Conn, raw: Option<&str>) -> Result<Option<RecordId>, DbError> {
    let key = raw.map(texto::key).unwrap_or_default();
    if key.is_empty() {
        return Ok(None);
    }
    if let Some(id) = conn.sql("SELECT id FROM unit WHERE name = :name LIMIT 1").bind("name", &key).one::<RecordId>().await? {
        return Ok(Some(id));
    }
    let id = RecordId::new("unit", Uuid::new_v4());
    conn.sql("INSERT INTO unit(id, name) VALUES (:id, :name)").bind("id", &id).bind("name", &key).run().await?;
    Ok(Some(id))
}

/// The catalog partida (`item`) for `name` and `unit`, created on first use.
pub(super) async fn catalog_item(conn: &Conn, name: &str, unit: Option<&str>) -> Result<RecordId, DbError> {
    let trimmed = name.trim();
    let key = texto::key(trimmed);
    let folded = texto::fold(trimmed);
    let unit_id = catalog_unit(conn, unit).await?;
    if let Some(id) = conn
        .sql("SELECT id FROM item WHERE key = :key AND ifnull(unit, '') = ifnull(:unit, '') LIMIT 1")
        .bind("key", &key)
        .bind("unit", &unit_id)
        .one::<RecordId>()
        .await?
    {
        return Ok(id);
    }
    let id = RecordId::new("item", Uuid::new_v4());
    conn.sql("INSERT INTO item(id, name, unit, key, folded) VALUES (:id, :name, :unit, :key, :folded)")
        .bind("id", &id)
        .bind("name", trimmed)
        .bind("unit", &unit_id)
        .bind("key", &key)
        .bind("folded", &folded)
        .run()
        .await?;
    Ok(id)
}

#[derive(Deserialize)]
struct CatalogOfRow {
    kind: String,
    item: String,
    unit: Option<String>,
    catalog: Option<RecordId>,
}

/// The catalog partida of `item_id` once renamed to `name`/`unit`: keeps the current one if
/// unchanged, resolves/creates the matching entry otherwise, `None` for titles.
pub(super) async fn catalog_of(conn: &Conn, item_id: &RecordId, name: &str, unit: Option<&str>) -> Result<Option<RecordId>, DbError> {
    let Some(row) = conn
        .sql("SELECT kind, item, unit, catalog FROM project_item WHERE id = :id")
        .bind("id", item_id)
        .one::<CatalogOfRow>()
        .await?
    else {
        return Ok(None);
    };
    if row.kind == "title" {
        return Ok(None);
    }
    if row.catalog.is_some() && row.item == name && row.unit.as_deref() == unit {
        return Ok(row.catalog);
    }
    Ok(Some(catalog_item(conn, name, unit).await?))
}

/// The catalog input (`input`) for `name`, `unit` and `kind`, created on first use.
pub(super) async fn catalog_input(conn: &Conn, name: &str, unit: &str, kind: &RecordId) -> Result<RecordId, DbError> {
    let trimmed = name.trim();
    let key = texto::key(trimmed);
    let folded = texto::fold(trimmed);
    let unit_id = catalog_unit(conn, Some(unit)).await?.ok_or(Rule::Empty(Field::Unit))?;
    if let Some(id) = conn
        .sql("SELECT id FROM input WHERE key = :key AND unit = :unit AND input_type = :kind LIMIT 1")
        .bind("key", &key)
        .bind("unit", &unit_id)
        .bind("kind", kind)
        .one::<RecordId>()
        .await?
    {
        return Ok(id);
    }
    let id = RecordId::new("input", Uuid::new_v4());
    conn.sql("INSERT INTO input(id, name, unit, input_type, key, folded) VALUES (:id, :name, :unit, :kind, :key, :folded)")
        .bind("id", &id)
        .bind("name", trimmed)
        .bind("unit", &unit_id)
        .bind("kind", kind)
        .bind("key", &key)
        .bind("folded", &folded)
        .run()
        .await?;
    Ok(id)
}

/// Finds a `project_input` in `project` whose catalog input has the same `key` as `name`
/// (optionally excluding `exclude`).
pub(super) async fn find_project_input_by_name(
    conn: &Conn,
    project: &RecordId,
    name: &str,
    exclude: Option<&RecordId>,
) -> Result<Option<RecordId>, DbError> {
    let key = texto::key(name);
    match exclude {
        None => {
            conn.sql(
                "SELECT pi.id FROM project_input pi
                 JOIN input i ON i.id = pi.input
                 WHERE pi.project = :project AND i.key = :key
                 LIMIT 1",
            )
            .bind("project", project)
            .bind("key", &key)
            .one::<RecordId>()
            .await
        }
        Some(ex) => {
            conn.sql(
                "SELECT pi.id FROM project_input pi
                 JOIN input i ON i.id = pi.input
                 WHERE pi.project = :project AND pi.id <> :exclude AND i.key = :key
                 LIMIT 1",
            )
            .bind("project", project)
            .bind("exclude", ex)
            .bind("key", &key)
            .one::<RecordId>()
            .await
        }
    }
}

/// Removes any `project_input` in `freed` that no `project_acu` row references anymore.
pub(super) async fn release_inputs(conn: &Conn, freed: &[RecordId]) -> Result<(), DbError> {
    if freed.is_empty() {
        return Ok(());
    }
    let mut seen = FxHashSet::with_capacity_and_hasher(freed.len(), Default::default());
    let unique: Vec<&RecordId> = freed.iter().filter(|id| seen.insert(*id)).collect();
    conn.sql(
        "DELETE FROM project_input \
         WHERE id IN (SELECT value FROM json_each(:freed)) \
           AND NOT EXISTS (SELECT 1 FROM project_acu WHERE dst = project_input.id)",
    )
    .bind_json("freed", &unique)
    .run()
    .await?;
    Ok(())
}

/// Closes a gap at `gap`: shifts later siblings and their subtrees one position up (`02 -> 01`).
/// Updates in ascending `code` order so each row moves into a slot already vacated.
pub(super) async fn close_gap(conn: &Conn, project: &RecordId, gap: &str) -> Result<(), DbError> {
    if gap.len() < 2 {
        return Ok(());
    }
    let cut = gap.len() - 2;
    let prefix = gap.get(..cut).ok_or_else(|| Rule::BadCode(gap.to_owned()))?;
    let end = if cut == 0 {
        "a".to_owned()
    } else {
        format!("{}/", gap.get(..cut - 1).ok_or_else(|| Rule::BadCode(gap.to_owned()))?)
    };
    let rows: Vec<(RecordId, String)> = conn
        .sql("SELECT id, code FROM project_item WHERE project = :project AND code > :gap AND code < :end ORDER BY code ASC")
        .bind("project", project)
        .bind("gap", gap)
        .bind("end", &end)
        .all()
        .await?;
    for (id, code) in rows {
        let Some(num) = code.get(cut..cut + 2).and_then(|s| s.parse::<usize>().ok()).and_then(|n| n.checked_sub(1)) else {
            return Err(Rule::BadCode(code).into());
        };
        let tail = code.get(cut + 2..).ok_or_else(|| Rule::BadCode(code.clone()))?;
        let new_code = format!("{prefix}{num:02}{tail}");
        conn.sql("UPDATE project_item SET code = :code WHERE id = :id")
            .bind("code", &new_code)
            .bind("id", &id)
            .run()
            .await?;
    }
    Ok(())
}

/// Shifts rows from `from_code` to the end of its level down by `delta` (`01 -> 02`).
/// Updates in descending `code` order so each row moves into a slot already vacated.
pub(super) async fn shift_down(conn: &Conn, project: &RecordId, from_code: &str, delta: usize) -> Result<(), DbError> {
    if delta == 0 || from_code.len() < 2 {
        return Ok(());
    }
    let cut = from_code.len() - 2;
    let end = if cut == 0 {
        "a".to_owned()
    } else {
        format!("{}/", from_code.get(..cut - 1).ok_or_else(|| Rule::BadCode(from_code.to_owned()))?)
    };
    let rows: Vec<(RecordId, String)> = conn
        .sql("SELECT id, code FROM project_item WHERE project = :project AND code >= :from AND code < :end ORDER BY code DESC")
        .bind("project", project)
        .bind("from", from_code)
        .bind("end", &end)
        .all()
        .await?;
    for (id, code) in rows {
        let Some(num) = code.get(cut..cut + 2).and_then(|s| s.parse::<usize>().ok()) else {
            return Err(Rule::BadCode(code).into());
        };
        let head = code.get(..cut).ok_or_else(|| Rule::BadCode(code.clone()))?;
        let tail = code.get(cut + 2..).ok_or_else(|| Rule::BadCode(code.clone()))?;
        let new_code = format!("{head}{:02}{tail}", num + delta);
        conn.sql("UPDATE project_item SET code = :code WHERE id = :id")
            .bind("code", &new_code)
            .bind("id", &id)
            .run()
            .await?;
    }
    Ok(())
}

#[derive(Deserialize)]
struct ExistingItem {
    project: RecordId,
    kind: String,
    code: Option<String>,
    parent: Option<RecordId>,
}

/// Creates or updates a sheet row (`title` or `item`), resolving its parent from `code`,
/// closing any gap left by a move, shifting down collisions, and assigning its catalog entry.
#[allow(clippy::too_many_arguments)]
pub(super) async fn save_and_place_item(
    conn: &Conn,
    project: &RecordId,
    id: Option<RecordId>,
    new_id: Option<RecordId>,
    parent_item: Option<RecordId>,
    kind: ItemKind,
    code: Option<String>,
    name: &str,
    unit: Option<String>,
    productivity: f64,
) -> Result<RecordId, DbError> {
    let existing = if let Some(ref item_id) = id {
        let row = conn
            .sql("SELECT project, kind, code, parent FROM project_item WHERE id = :id")
            .bind("id", item_id)
            .one::<ExistingItem>()
            .await?;
        match row {
            Some(r) if r.kind == "subitem" => return Err(Rule::SubitemHasCode.into()),
            Some(r) if r.project != *project => return Err(Rule::ItemOtherProject.into()),
            None => return Err(Rule::ItemOtherProject.into()),
            Some(r) => Some(r),
        }
    } else {
        None
    };

    // A typed code also picks the container: the title whose code is its prefix (02.03 for 02.03.01).
    let target: Option<RecordId> = if let Some(ref c) = code {
        if let Some((parent_code, _)) = c.rsplit_once('.') {
            let found = conn
                .sql("SELECT id FROM project_item WHERE project = :project AND code = :code AND kind = 'title' LIMIT 1")
                .bind("project", project)
                .bind("code", parent_code)
                .one::<RecordId>()
                .await?;
            let Some(found) = found else {
                return Err(Rule::NoParentTitle { parent: parent_code.to_owned(), code: c.clone() }.into());
            };
            Some(found)
        } else {
            None
        }
    } else {
        parent_item
    };

    if id.is_none()
        && let Some(ref t) = target
    {
        let ok = conn
            .sql("SELECT 1 FROM project_item WHERE id = :id AND project = :project AND kind = 'title'")
            .bind("id", t)
            .bind("project", project)
            .exists()
            .await?;
        if !ok {
            return Err(Rule::PickParentTitle.into());
        }
    }

    let old_code = existing.as_ref().and_then(|r| r.code.as_deref());
    let moving = id.is_some() && code.is_some() && code.as_deref() != old_code;
    if moving {
        let old = old_code.unwrap_or("");
        let new_c = code.as_deref().unwrap_or("");
        if !old.is_empty() && new_c.starts_with(&format!("{old}.")) {
            return Err(Rule::TitleInsideItself.into());
        }
        // Park subtree at "00" (codes start at "01"), then close the gap it left.
        let old_end = format!("{old}/");
        let parked_rows: Vec<(RecordId, String)> = conn
            .sql("SELECT id, code FROM project_item WHERE project = :project AND code >= :old AND code < :end ORDER BY code ASC")
            .bind("project", project)
            .bind("old", old)
            .bind("end", &old_end)
            .all()
            .await?;
        for (rid, rcode) in parked_rows {
            let parked = format!("00{}", &rcode[old.len()..]);
            conn.sql("UPDATE project_item SET code = :code WHERE id = :id")
                .bind("code", &parked)
                .bind("id", &rid)
                .run()
                .await?;
        }
        close_gap(conn, project, old).await?;
    }

    let typed_last = code.as_deref().map(|c| c.rsplit('.').next().unwrap_or(c));
    let target_code: Option<String> = match &target {
        Some(t) => conn.sql("SELECT code FROM project_item WHERE id = :id").bind("id", t).one::<Option<String>>().await?.flatten(),
        None => None,
    };
    let final_code: Option<String> = if !moving {
        code.clone()
    } else if let Some(ref tc) = target_code {
        Some(format!("{tc}.{}", typed_last.unwrap_or("")))
    } else {
        typed_last.map(str::to_owned)
    };

    let placing = code.is_some() && (id.is_none() || moving);
    let level_last: Option<String> = if id.is_some() && !moving {
        None
    } else if let Some(ref t) = target {
        conn.sql("SELECT code FROM project_item WHERE parent = :parent AND code IS NOT NULL ORDER BY code DESC LIMIT 1")
            .bind("parent", t)
            .one::<String>()
            .await?
    } else {
        conn.sql("SELECT code FROM project_item WHERE project = :project AND parent IS NULL AND code IS NOT NULL ORDER BY code DESC LIMIT 1")
            .bind("project", project)
            .one::<String>()
            .await?
    };

    let prefix = target_code.as_deref().map(|tc| format!("{tc}.")).unwrap_or_default();
    let next: usize = level_last
        .as_deref()
        .and_then(|c| c.rsplit('.').next())
        .and_then(|s| s.parse::<usize>().ok())
        .unwrap_or(0)
        + 1;
    let next_code = format!("{prefix}{next:02}");
    let typed_num: usize = typed_last.and_then(|s| s.parse::<usize>().ok()).unwrap_or(0);

    if ((code.is_none() && id.is_none()) || (placing && typed_num == next)) && next > 99 {
        return Err(Rule::LevelFull.into());
    }
    if placing && (typed_num > next || typed_num < 1) {
        return Err(Rule::CodeGap(next_code).into());
    }

    let taken = if placing {
        let fc = final_code.as_deref().unwrap_or("");
        conn.sql("SELECT 1 FROM project_item WHERE project = :project AND code = :code LIMIT 1")
            .bind("project", project)
            .bind("code", fc)
            .exists()
            .await?
    } else {
        false
    };
    if taken && next > 99 {
        return Err(Rule::LevelFull.into());
    }
    if taken {
        shift_down(conn, project, final_code.as_deref().unwrap_or(""), 1).await?;
    }

    let key = texto::key(name);
    if let Some(item_id) = id {
        if moving {
            let fc = final_code.as_deref().unwrap_or("");
            let parked: Vec<(RecordId, String)> = conn
                .sql("SELECT id, code FROM project_item WHERE project = :project AND code >= '00' AND code < '00/' ORDER BY code ASC")
                .bind("project", project)
                .all()
                .await?;
            for (rid, rcode) in parked {
                let landed = format!("{fc}{}", &rcode[2..]);
                conn.sql("UPDATE project_item SET code = :code WHERE id = :id")
                    .bind("code", &landed)
                    .bind("id", &rid)
                    .run()
                    .await?;
            }
            if existing.as_ref().and_then(|r| r.parent.as_ref()) != target.as_ref() {
                conn.sql("UPDATE project_item SET parent = :parent WHERE id = :id")
                    .bind("parent", &target)
                    .bind("id", &item_id)
                    .run()
                    .await?;
            }
        }
        let catalog = catalog_of(conn, &item_id, name, unit.as_deref()).await?;
        conn.sql("UPDATE project_item SET item = :name, key = :key, unit = :unit, productivity = :productivity, catalog = :catalog WHERE id = :id")
            .bind("name", name)
            .bind("key", &key)
            .bind("unit", &unit)
            .bind("productivity", productivity)
            .bind("catalog", &catalog)
            .bind("id", &item_id)
            .run()
            .await?;
        Ok(item_id)
    } else {
        let created = new_id.unwrap_or_else(|| RecordId::new("project_item", Uuid::new_v4()));
        let assigned_code = final_code.unwrap_or(next_code);
        let catalog = if kind == ItemKind::Title { None } else { Some(catalog_item(conn, name, unit.as_deref()).await?) };
        conn.sql(
            "INSERT INTO project_item(id, project, parent, kind, code, item, key, unit, productivity, catalog)
             VALUES (:id, :project, :parent, :kind, :code, :name, :key, :unit, :productivity, :catalog)",
        )
        .bind("id", &created)
        .bind("project", project)
        .bind("parent", &target)
        .bind("kind", kind.as_str())
        .bind("code", &assigned_code)
        .bind("name", name)
        .bind("key", &key)
        .bind("unit", &unit)
        .bind("productivity", productivity)
        .bind("catalog", &catalog)
        .run()
        .await?;
        Ok(created)
    }
}

/// Every `project_item` reachable from `start` through one or more `project_sub` edges (BFS).
pub(super) async fn reachable_subs(conn: &Conn, start: &RecordId) -> Result<Vec<RecordId>, DbError> {
    let mut visited = FxHashSet::default();
    let mut order = Vec::new();
    let mut queue = VecDeque::new();
    queue.push_back(start.clone());
    while let Some(curr) = queue.pop_front() {
        let nexts: Vec<RecordId> = conn.sql("SELECT dst FROM project_sub WHERE src = :src").bind("src", &curr).all().await?;
        for next in nexts {
            if visited.insert(next.clone()) {
                order.push(next.clone());
                queue.push_back(next);
            }
        }
    }
    Ok(order)
}

#[derive(Deserialize)]
struct ExistingAcu {
    id: RecordId,
    quantity: f64,
    crew_size: f64,
    waste: Option<f64>,
}

/// Moves an ACU row `(quantity, crew, waste)` onto `(item, input)`, combining with any existing
/// row on that pair so the partida's cost stays identical (`fn::join_acu_row`).
pub(super) async fn join_acu_row(
    conn: &Conn,
    item: &RecordId,
    input: &RecordId,
    quantity: f64,
    crew: f64,
    waste: Option<f64>,
) -> Result<(), DbError> {
    let existing = conn
        .sql("SELECT id, quantity, crew_size, waste FROM project_acu WHERE src = :item AND dst = :input LIMIT 1")
        .bind("item", item)
        .bind("input", input)
        .one::<ExistingAcu>()
        .await?;
    let Some(row) = existing else {
        let id = RecordId::new("project_acu", Uuid::new_v4());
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

    let unit_name: String = conn
        .sql(
            "SELECT u.name FROM project_input pi
             JOIN input i ON i.id = pi.input
             JOIN unit u ON u.id = i.unit
             WHERE pi.id = :input",
        )
        .bind("input", input)
        .one::<String>()
        .await?
        .unwrap_or_default();
    if unit_name.trim() == "%mo" {
        conn.sql("UPDATE project_acu SET quantity = :q WHERE id = :id")
            .bind("q", row.quantity + quantity)
            .bind("id", &row.id)
            .run()
            .await?;
        return Ok(());
    }

    let (hours_per_day, productivity): (Option<f64>, f64) = conn
        .sql("SELECT hours_per_day, productivity FROM project_item WHERE id = :item")
        .bind("item", item)
        .one::<(Option<f64>, f64)>()
        .await?
        .unwrap_or((None, 0.0));
    let kept_crew = row.crew_size > 0.0;
    let added_crew = crew > 0.0;
    let hours = hours_per_day.unwrap_or(8.0);
    let per_crew = if kept_crew == added_crew {
        1.0
    } else if hours > 0.0 && productivity > 0.0 {
        hours / productivity
    } else {
        0.0
    };
    let kept = if kept_crew { row.crew_size * per_crew } else { row.quantity };
    let added = if added_crew { crew * per_crew } else { quantity };
    let total = kept + added;
    let joined_waste = if total > 0.0 {
        Some((kept * row.waste.unwrap_or(0.0) + added * waste.unwrap_or(0.0)) / total)
    } else {
        row.waste
    };

    if kept_crew == added_crew {
        conn.sql("UPDATE project_acu SET quantity = :q, crew_size = :c, waste = :w WHERE id = :id")
            .bind("q", row.quantity + quantity)
            .bind("c", row.crew_size + crew)
            .bind("w", joined_waste)
            .bind("id", &row.id)
            .run()
            .await?;
    } else if per_crew > 0.0 {
        conn.sql("UPDATE project_acu SET crew_size = :c, quantity = :q, waste = :w WHERE id = :id")
            .bind("c", total / per_crew)
            .bind("q", total)
            .bind("w", joined_waste)
            .bind("id", &row.id)
            .run()
            .await?;
    } else {
        conn.sql("UPDATE project_acu SET crew_size = 0, quantity = :q, waste = :w WHERE id = :id")
            .bind("q", total)
            .bind("w", joined_waste)
            .bind("id", &row.id)
            .run()
            .await?;
    }
    Ok(())
}

#[derive(Clone, Deserialize)]
struct CopyItemInfo {
    id: RecordId,
    project: RecordId,
    key: String,
    unit: Option<String>,
    item: String,
    productivity: f64,
    hours_per_day: Option<f64>,
    specs: Option<String>,
    catalog: Option<RecordId>,
}

#[derive(Clone, Deserialize)]
struct Namesake {
    id: RecordId,
    key: String,
    unit: Option<String>,
    kind: String,
}

#[derive(Deserialize)]
struct SourceAcuRow {
    input: RecordId,
    key: String,
    quantity: f64,
    crew_size: f64,
    waste: Option<f64>,
}

#[derive(Deserialize)]
struct ProjectInputRef {
    id: RecordId,
    input: RecordId,
    key: String,
}

#[derive(Deserialize)]
struct SourceSubRow {
    dst: RecordId,
    quantity: f64,
    waste: Option<f64>,
}

fn partida_for(project: &RecordId, used: &CopyItemInfo, namesakes: &[Namesake]) -> Option<RecordId> {
    if used.project == *project {
        return Some(used.id.clone());
    }
    let mut first_match: Option<&Namesake> = None;
    for row in namesakes {
        if row.key == used.key && row.unit == used.unit {
            if row.kind == "subitem" {
                return Some(row.id.clone());
            }
            if first_match.is_none() {
                first_match = Some(row);
            }
        }
    }
    first_match.map(|r| r.id.clone())
}

async fn copy_acu_rows(conn: &Conn, to: &RecordId, from: &RecordId, inputs: &[ProjectInputRef]) -> Result<(), DbError> {
    let rows: Vec<SourceAcuRow> = conn
        .sql(
            "SELECT pi.input AS input, i.key AS key, pi.price AS price, a.quantity AS quantity, a.crew_size AS crew_size, a.waste AS waste
             FROM project_acu a
             JOIN project_input pi ON pi.id = a.dst
             JOIN input i ON i.id = pi.input
             WHERE a.src = :from",
        )
        .bind("from", from)
        .all()
        .await?;
    for row in rows {
        let target = inputs
            .iter()
            .find(|h| h.input == row.input)
            .or_else(|| inputs.iter().find(|h| h.key == row.key))
            .map(|h| &h.id);
        let Some(target) = target else {
            continue;
        };
        let exists = conn
            .sql("SELECT 1 FROM project_acu WHERE src = :src AND dst = :dst LIMIT 1")
            .bind("src", to)
            .bind("dst", target)
            .exists()
            .await?;
        if !exists {
            let id = RecordId::new("project_acu", Uuid::new_v4());
            conn.sql("INSERT INTO project_acu(id, src, dst, quantity, crew_size, waste) VALUES (:id, :src, :dst, :quantity, :crew, :waste)")
                .bind("id", &id)
                .bind("src", to)
                .bind("dst", target)
                .bind("quantity", row.quantity)
                .bind("crew", row.crew_size)
                .bind("waste", row.waste)
                .run()
                .await?;
        }
    }
    Ok(())
}

async fn relate_sub(conn: &Conn, project: &RecordId, src: &RecordId, dst: &RecordId, quantity: f64, waste: Option<f64>) -> Result<(), DbError> {
    if src == dst || reachable_subs(conn, dst).await?.iter().any(|id| id == src) {
        let dst_name: String = conn.sql("SELECT item FROM project_item WHERE id = :id").bind("id", dst).one::<String>().await?.unwrap_or_default();
        let src_name: String = conn.sql("SELECT item FROM project_item WHERE id = :id").bind("id", src).one::<String>().await?.unwrap_or_default();
        return Err(Rule::CycleCopy { item: dst_name, uses: src_name }.into());
    }
    let exists = conn
        .sql("SELECT 1 FROM project_sub WHERE src = :src AND dst = :dst LIMIT 1")
        .bind("src", src)
        .bind("dst", dst)
        .exists()
        .await?;
    if !exists {
        let id = RecordId::new("project_sub", Uuid::new_v4());
        conn.sql("INSERT INTO project_sub(id, src, dst, project, quantity, waste) VALUES (:id, :src, :dst, :project, :quantity, :waste)")
            .bind("id", &id)
            .bind("src", src)
            .bind("dst", dst)
            .bind("project", project)
            .bind("quantity", quantity)
            .bind("waste", waste)
            .run()
            .await?;
    }
    Ok(())
}

/// Copies the yield, ACU rows and subpartidas (at any depth) of `copy_from` into `copy_into`.
/// Existing inputs and subpartidas in `project` keep their price and analysis; missing ones are
/// created. `copy_fresh`, if given, is excluded from namesake matching so a newly created
/// subpartida does not reference itself.
pub(super) async fn copy_into(
    conn: &Conn,
    project: &RecordId,
    copy_from: &RecordId,
    copy_into: &RecordId,
    copy_fresh: Option<&RecordId>,
) -> Result<(), DbError> {
    let reach_ids = reachable_subs(conn, copy_from).await?;
    let mut reach_infos: Vec<CopyItemInfo> = Vec::with_capacity(reach_ids.len());
    if !reach_ids.is_empty() {
        let fetched: Vec<CopyItemInfo> = conn
            .sql(
                "SELECT id, project, key, unit, item, productivity, hours_per_day, specs, catalog
                 FROM project_item
                 WHERE id IN (SELECT value FROM json_each(:ids))",
            )
            .bind_json("ids", &reach_ids)
            .all()
            .await?;
        let mut by_id: FxHashMap<RecordId, CopyItemInfo> = fetched.into_iter().map(|r| (r.id.clone(), r)).collect();
        for id in &reach_ids {
            if let Some(info) = by_id.remove(id) {
                reach_infos.push(info);
            }
        }
    }

    let copy_keys: Vec<String> = {
        let mut set = FxHashSet::default();
        reach_infos.iter().filter(|r| set.insert(r.key.clone())).map(|r| r.key.clone()).collect()
    };
    let mut namesakes: Vec<Namesake> = if copy_keys.is_empty() {
        Vec::new()
    } else {
        conn.sql(
            "SELECT id, key, unit, kind FROM project_item
             WHERE project = :project AND kind <> 'title' AND key IN (SELECT value FROM json_each(:keys))",
        )
        .bind("project", project)
        .bind_json("keys", &copy_keys)
        .all::<Namesake>()
        .await?
        .into_iter()
        .filter(|r| copy_fresh.is_none_or(|fresh| r.id != *fresh))
        .collect()
    };

    let missing: Vec<CopyItemInfo> = reach_infos.iter().filter(|u| partida_for(project, u, &namesakes).is_none()).cloned().collect();

    let mut copy_sources: Vec<RecordId> = Vec::with_capacity(1 + missing.len());
    copy_sources.push(copy_from.clone());
    copy_sources.extend(missing.iter().map(|m| m.id.clone()));

    let source_input_rows: Vec<(RecordId, String, f64)> = conn
        .sql(
            "SELECT pi.input, i.key, pi.price
             FROM project_acu a
             JOIN project_input pi ON pi.id = a.dst
             JOIN input i ON i.id = pi.input
             WHERE a.src IN (SELECT value FROM json_each(:sources))",
        )
        .bind_json("sources", &copy_sources)
        .all()
        .await?;

    let row_keys: Vec<String> = {
        let mut set = FxHashSet::default();
        source_input_rows.iter().filter(|(_, k, _)| set.insert(k.clone())).map(|(_, k, _)| k.clone()).collect()
    };
    let mut inputs: Vec<ProjectInputRef> = if row_keys.is_empty() {
        Vec::new()
    } else {
        conn.sql(
            "SELECT pi.id AS id, pi.input AS input, i.key AS key
             FROM project_input pi
             JOIN input i ON i.id = pi.input
             WHERE pi.project = :project AND i.key IN (SELECT value FROM json_each(:keys))",
        )
        .bind("project", project)
        .bind_json("keys", &row_keys)
        .all()
        .await?
    };

    let mut have_keys: FxHashSet<String> = inputs.iter().map(|h| h.key.clone()).collect();
    for (cat_input, key, price) in source_input_rows {
        if have_keys.insert(key.clone()) {
            let new_pi = RecordId::new("project_input", Uuid::new_v4());
            conn.sql("INSERT INTO project_input(id, project, input, price) VALUES (:id, :project, :input, :price)")
                .bind("id", &new_pi)
                .bind("project", project)
                .bind("input", &cat_input)
                .bind("price", price)
                .run()
                .await?;
            inputs.push(ProjectInputRef { id: new_pi, input: cat_input, key });
        }
    }

    // Copy yield from source.
    if let Some((prod, hours)) = conn
        .sql("SELECT productivity, hours_per_day FROM project_item WHERE id = :id")
        .bind("id", copy_from)
        .one::<(f64, Option<f64>)>()
        .await?
    {
        conn.sql("UPDATE project_item SET productivity = :prod, hours_per_day = :hours WHERE id = :id")
            .bind("prod", prod)
            .bind("hours", hours)
            .bind("id", copy_into)
            .run()
            .await?;
    }
    copy_acu_rows(conn, copy_into, copy_from, &inputs).await?;

    // Deduplicate missing subpartidas by (key, unit) and create each once.
    let mut seen_pairs: FxHashSet<(String, Option<String>)> = FxHashSet::default();
    let mut created_pairs: Vec<(CopyItemInfo, RecordId)> = Vec::new();
    for used in &missing {
        if seen_pairs.insert((used.key.clone(), used.unit.clone())) {
            let to = RecordId::new("project_item", Uuid::new_v4());
            conn.sql(
                "INSERT INTO project_item(id, project, kind, item, key, unit, productivity, hours_per_day, specs, catalog)
                 VALUES (:id, :project, 'subitem', :item, :key, :unit, :prod, :hours, :specs, :catalog)",
            )
            .bind("id", &to)
            .bind("project", project)
            .bind("item", &used.item)
            .bind("key", &used.key)
            .bind("unit", &used.unit)
            .bind("prod", used.productivity)
            .bind("hours", used.hours_per_day)
            .bind("specs", &used.specs)
            .bind("catalog", &used.catalog)
            .run()
            .await?;
            copy_acu_rows(conn, &to, &used.id, &inputs).await?;
            namesakes.push(Namesake { id: to.clone(), key: used.key.clone(), unit: used.unit.clone(), kind: "subitem".to_owned() });
            created_pairs.push((used.clone(), to));
        }
    }
    let _ = created_pairs;

    // Lookup map for all reach items by id.
    let reach_map: FxHashMap<RecordId, CopyItemInfo> = reach_infos.into_iter().map(|r| (r.id.clone(), r)).collect();

    // Re-link subpartida edges for source and every missing subpartida.
    for from_id in std::iter::once(copy_from).chain(missing.iter().map(|m| &m.id)) {
        let to_id = if from_id == copy_from {
            copy_into.clone()
        } else {
            let Some(info) = reach_map.get(from_id) else {
                continue;
            };
            let Some(resolved) = partida_for(project, info, &namesakes) else {
                continue;
            };
            resolved
        };
        let sub_rows: Vec<SourceSubRow> = conn
            .sql("SELECT dst, quantity, waste FROM project_sub WHERE src = :src")
            .bind("src", from_id)
            .all()
            .await?;
        for row in sub_rows {
            let Some(dst_info) = reach_map.get(&row.dst) else {
                continue;
            };
            if let Some(out) = partida_for(project, dst_info, &namesakes) {
                relate_sub(conn, project, &to_id, &out, row.quantity, row.waste).await?;
            }
        }
    }

    Ok(())
}

/// Resolves a catalog `item` id to its largest analysis in any project (excluding `exclude_item`),
/// or passes through a `project_item` id as-is.
pub(super) async fn resolve_sub_source(
    conn: &Conn,
    source: Option<&RecordId>,
    exclude_item: Option<&RecordId>,
) -> Result<Option<RecordId>, DbError> {
    let Some(src) = source else {
        return Ok(None);
    };
    if src.table.as_str() == "item" {
        let sql = if exclude_item.is_some() {
            "SELECT pi.id FROM project_item pi
             WHERE pi.catalog = :catalog AND pi.id <> :exclude
               AND ((SELECT COUNT(*) FROM project_acu WHERE src = pi.id) + (SELECT COUNT(*) FROM project_sub WHERE src = pi.id)) > 0
             ORDER BY ((SELECT COUNT(*) FROM project_acu WHERE src = pi.id) + (SELECT COUNT(*) FROM project_sub WHERE src = pi.id)) DESC
             LIMIT 1"
        } else {
            "SELECT pi.id FROM project_item pi
             WHERE pi.catalog = :catalog
               AND ((SELECT COUNT(*) FROM project_acu WHERE src = pi.id) + (SELECT COUNT(*) FROM project_sub WHERE src = pi.id)) > 0
             ORDER BY ((SELECT COUNT(*) FROM project_acu WHERE src = pi.id) + (SELECT COUNT(*) FROM project_sub WHERE src = pi.id)) DESC
             LIMIT 1"
        };
        let mut q = conn.sql(sql).bind("catalog", src);
        if let Some(ex) = exclude_item {
            q = q.bind("exclude", ex);
        }
        return q.one::<RecordId>().await;
    }
    Ok(Some(src.clone()))
}
