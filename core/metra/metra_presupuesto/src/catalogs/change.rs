//! Changes to the catalogs, from the catalogs screen: each one reaches every project of the
//! database, which the screen says before it is made. A catalog stays one row per name: a name
//! another row already has is refused (`Rule::CatalogTaken`), never repeated.

use metra_comun::{
    DbError, RecordId, Uuid,
    db::{Conn, Json},
    rule::{Field, Rule, Thing},
    texto,
};
use rustc_hash::FxHashSet;
use serde::{Deserialize, Serialize};

use super::CatalogList;
use crate::change::{bar_fields, check_id, checked_index, input_text, item_text, required};
use crate::formula::index_code;
use crate::formula::indices::{IndexImport, write_import};

/// A change to one catalog, or to several rows of one.
#[derive(Clone, Debug, PartialEq)]
pub enum CatalogChange {
    /// An input: new (`id` none) or edited everywhere it is used.
    SaveInput { id: Option<RecordId>, name: String, unit: String, kind: RecordId, index: Option<String> },
    /// A partida: new or edited everywhere; the partidas of every project take its name and unit.
    SaveItem { id: Option<RecordId>, name: String, unit: String },
    /// A unified index: new (by its `code`) or renamed; the code never changes.
    SaveIndex { id: Option<RecordId>, code: String, name: String },
    /// A unit: new or renamed everywhere.
    SaveUnit { id: Option<RecordId>, name: String },
    /// A steel bar; the rows written with it keep their own values.
    SaveBar { id: Option<RecordId>, name: String, diameter: f64, weight: f64, hook: f64, splice: f64 },
    /// Rows of `list` leave. Inputs take their ACU rows in every project with them, indices
    /// leave the inputs and pie lines without one; partidas and units leave only where nothing
    /// uses them (a partida is deleted in its budget).
    Delete { list: CatalogList, ids: Vec<RecordId> },
    /// Entries of `list` (inputs, partidas, units) replaced by `to` in every project: what used
    /// them uses it, and they leave (`replace.rs`).
    Replace { list: CatalogList, from: Vec<RecordId>, to: RecordId },
    /// Indices read from a file (with their months already set): names and values for every
    /// project; returns how many indices it brought.
    ImportIndices(IndexImport),
}

async fn ensure_unit(conn: &Conn, unit_key: &str) -> Result<RecordId, DbError> {
    if let Some(id) = conn.sql("SELECT id FROM unit WHERE name = :name LIMIT 1").bind("name", unit_key).one::<RecordId>().await? {
        return Ok(id);
    }
    let id = RecordId::new("unit", Uuid::new_v4().to_string());
    conn.sql("INSERT INTO unit(id, name) VALUES (:id, :name)").bind("id", &id).bind("name", unit_key).run().await?;
    Ok(id)
}

/// Makes `change` in one transaction; returns how many rows a delete or a replace took (zero
/// otherwise).
pub async fn change_catalog(connection: &Conn, change: CatalogChange) -> Result<usize, DbError> {
    match change {
        CatalogChange::SaveInput { id, name, unit, kind, index } => {
            check_id(id.as_ref(), "input")?;
            check_id(Some(&kind), "input_type")?;
            input_text(&name, &unit)?;
            let index = checked_index(index.as_deref())?;
            let name = name.trim().to_owned();
            let key = texto::key(&name);
            let folded = texto::fold(&name);
            let unit_key = texto::key(&unit);
            connection
                .tx(async |conn| {
                    let taken = conn
                        .sql(
                            "SELECT 1 FROM input i \
                             JOIN unit u ON u.id = i.unit \
                             WHERE i.key = :key AND u.name = :unit_key AND i.input_type = :kind \
                               AND (:id IS NULL OR i.id <> :id) \
                             LIMIT 1",
                        )
                        .bind("key", &key)
                        .bind("unit_key", &unit_key)
                        .bind("kind", &kind)
                        .bind("id", id.as_ref())
                        .exists()
                        .await?;
                    if taken {
                        return Err(Rule::CatalogTaken.into());
                    }
                    let unit_id = ensure_unit(conn, &unit_key).await?;
                    match id {
                        None => {
                            let new_id = RecordId::new("input", Uuid::new_v4().to_string());
                            conn.sql(
                                "INSERT INTO input(id, name, unit, input_type, key, folded, iu) \
                                 VALUES (:id, :name, :unit, :kind, :key, :folded, :iu)",
                            )
                            .bind("id", &new_id)
                            .bind("name", &name)
                            .bind("unit", &unit_id)
                            .bind("kind", &kind)
                            .bind("key", &key)
                            .bind("folded", &folded)
                            .bind("iu", index.as_deref())
                            .run()
                            .await?;
                        }
                        Some(id) => {
                            if !conn.sql("SELECT 1 FROM input WHERE id = :id").bind("id", &id).exists().await? {
                                return Err(Rule::Gone(Thing::Input).into());
                            }
                            conn.sql(
                                "UPDATE input SET name = :name, unit = :unit, input_type = :kind, \
                                 key = :key, folded = :folded, iu = :iu WHERE id = :id",
                            )
                            .bind("name", &name)
                            .bind("unit", &unit_id)
                            .bind("kind", &kind)
                            .bind("key", &key)
                            .bind("folded", &folded)
                            .bind("iu", index.as_deref())
                            .bind("id", &id)
                            .run()
                            .await?;
                        }
                    }
                    Ok(0)
                })
                .await
        }
        CatalogChange::SaveItem { id, name, unit } => {
            check_id(id.as_ref(), "item")?;
            item_text(&name, &unit)?;
            let name = name.trim().to_owned();
            let key = texto::key(&name);
            let folded = texto::fold(&name);
            let unit_trimmed = unit.trim();
            let unit_text = (!unit_trimmed.is_empty()).then(|| unit_trimmed.to_owned());
            let unit_key = texto::key(unit_trimmed);
            connection
                .tx(async |conn| {
                    let taken = conn
                        .sql(
                            "SELECT 1 FROM item i \
                             LEFT JOIN unit u ON u.id = i.unit \
                             WHERE i.key = :key AND ifnull(u.name, '') = :unit_key \
                               AND (:id IS NULL OR i.id <> :id) \
                             LIMIT 1",
                        )
                        .bind("key", &key)
                        .bind("unit_key", &unit_key)
                        .bind("id", id.as_ref())
                        .exists()
                        .await?;
                    if taken {
                        return Err(Rule::CatalogTaken.into());
                    }
                    let unit_id = if unit_key.is_empty() { None } else { Some(ensure_unit(conn, &unit_key).await?) };
                    match id {
                        None => {
                            let new_id = RecordId::new("item", Uuid::new_v4().to_string());
                            conn.sql("INSERT INTO item(id, name, unit, key, folded) VALUES (:id, :name, :unit, :key, :folded)")
                                .bind("id", &new_id)
                                .bind("name", &name)
                                .bind("unit", unit_id.as_ref())
                                .bind("key", &key)
                                .bind("folded", &folded)
                                .run()
                                .await?;
                        }
                        Some(id) => {
                            if !conn.sql("SELECT 1 FROM item WHERE id = :id").bind("id", &id).exists().await? {
                                return Err(Rule::Gone(Thing::Item).into());
                            }
                            conn.sql("UPDATE item SET name = :name, unit = :unit, key = :key, folded = :folded WHERE id = :id")
                                .bind("name", &name)
                                .bind("unit", unit_id.as_ref())
                                .bind("key", &key)
                                .bind("folded", &folded)
                                .bind("id", &id)
                                .run()
                                .await?;
                            conn.sql("UPDATE project_item SET item = :name, key = :key, unit = :unit WHERE catalog = :id")
                                .bind("name", &name)
                                .bind("key", &key)
                                .bind("unit", unit_text.as_deref())
                                .bind("id", &id)
                                .run()
                                .await?;
                        }
                    }
                    Ok(0)
                })
                .await
        }
        CatalogChange::SaveIndex { id, code, name } => {
            check_id(id.as_ref(), "unified_index")?;
            required(&name, Field::IndexName, 120)?;
            let name = name.trim().to_owned();
            let code = match id {
                Some(_) => code,
                None => index_code(code.trim()).ok_or_else(|| Rule::BadIndex(code.clone()))?,
            };
            connection
                .tx(async |conn| {
                    match id {
                        None => {
                            let new_id = RecordId::new("unified_index", &code);
                            if conn.sql("SELECT 1 FROM unified_index WHERE id = :id").bind("id", &new_id).exists().await? {
                                return Err(Rule::CatalogTaken.into());
                            }
                            conn.sql("INSERT INTO unified_index(id, code, name) VALUES (:id, :code, :name)")
                                .bind("id", &new_id)
                                .bind("code", &code)
                                .bind("name", &name)
                                .run()
                                .await?;
                        }
                        Some(id) => {
                            if !conn.sql("SELECT 1 FROM unified_index WHERE id = :id").bind("id", &id).exists().await? {
                                return Err(Rule::Gone(Thing::Index).into());
                            }
                            conn.sql("UPDATE unified_index SET name = :name WHERE id = :id")
                                .bind("name", &name)
                                .bind("id", &id)
                                .run()
                                .await?;
                        }
                    }
                    Ok(0)
                })
                .await
        }
        CatalogChange::SaveUnit { id, name } => {
            check_id(id.as_ref(), "unit")?;
            required(&name, Field::Unit, 32)?;
            let display = name.trim().to_owned();
            let unit_key = texto::key(&display);
            connection
                .tx(async |conn| {
                    let taken = conn
                        .sql("SELECT 1 FROM unit WHERE name = :name AND (:id IS NULL OR id <> :id) LIMIT 1")
                        .bind("name", &unit_key)
                        .bind("id", id.as_ref())
                        .exists()
                        .await?;
                    if taken {
                        return Err(Rule::CatalogTaken.into());
                    }
                    match id {
                        None => {
                            let new_id = RecordId::new("unit", Uuid::new_v4().to_string());
                            conn.sql("INSERT INTO unit(id, name) VALUES (:id, :name)")
                                .bind("id", &new_id)
                                .bind("name", &unit_key)
                                .run()
                                .await?;
                        }
                        Some(id) => {
                            let old: Option<String> = conn.sql("SELECT name FROM unit WHERE id = :id").bind("id", &id).one().await?;
                            let Some(old) = old else {
                                return Err(Rule::Gone(Thing::Unit).into());
                            };
                            conn.sql("UPDATE unit SET name = :name WHERE id = :id")
                                .bind("name", &unit_key)
                                .bind("id", &id)
                                .run()
                                .await?;
                            conn.sql("UPDATE project_item SET unit = :display WHERE catalog IN (SELECT id FROM item WHERE unit = :id)")
                                .bind("display", &display)
                                .bind("id", &id)
                                .run()
                                .await?;
                            conn.sql("UPDATE project_overhead SET unit = :display WHERE unit = :old")
                                .bind("display", &display)
                                .bind("old", &old)
                                .run()
                                .await?;
                        }
                    }
                    Ok(0)
                })
                .await
        }
        CatalogChange::SaveBar { id, name, diameter, weight, hook, splice } => {
            check_id(id.as_ref(), "steel_bar")?;
            bar_fields(&name, diameter, weight, hook, splice)?;
            let name = name.trim().to_owned();
            connection
                .tx(async |conn| {
                    match id {
                        None => {
                            let new_id = RecordId::new("steel_bar", Uuid::new_v4().to_string());
                            conn.sql("INSERT INTO steel_bar(id, name, diameter, weight, hook, splice) VALUES (:id, :name, :diameter, :weight, :hook, :splice)")
                                .bind("id", &new_id)
                                .bind("name", &name)
                                .bind("diameter", diameter)
                                .bind("weight", weight)
                                .bind("hook", hook)
                                .bind("splice", splice)
                                .run()
                                .await?;
                        }
                        Some(id) => {
                            if !conn.sql("SELECT 1 FROM steel_bar WHERE id = :id").bind("id", &id).exists().await? {
                                return Err(Rule::Gone(Thing::Bar).into());
                            }
                            conn.sql("UPDATE steel_bar SET name = :name, diameter = :diameter, weight = :weight, hook = :hook, splice = :splice WHERE id = :id")
                                .bind("name", &name)
                                .bind("diameter", diameter)
                                .bind("weight", weight)
                                .bind("hook", hook)
                                .bind("splice", splice)
                                .bind("id", &id)
                                .run()
                                .await?;
                        }
                    }
                    Ok(0)
                })
                .await
        }
        CatalogChange::Replace { list, from, to } => super::replace::replace(connection, list, from, to).await,
        CatalogChange::ImportIndices(import) => {
            import.check()?;
            let codes = import.codes();
            connection.tx(async |conn| write_import(conn, &import).await).await?;
            Ok(codes)
        }
        CatalogChange::Delete { list, ids } => delete_catalog_rows(connection, list, ids).await,
    }
}

async fn delete_catalog_rows(connection: &Conn, list: CatalogList, ids: Vec<RecordId>) -> Result<usize, DbError> {
    if ids.is_empty() {
        return Ok(0);
    }
    ids.iter().try_for_each(|id| check_id(Some(id), list.table()))?;
    connection
        .tx(async |conn| match list {
            CatalogList::Inputs => {
                conn.sql("DELETE FROM project_acu WHERE dst IN (SELECT id FROM project_input WHERE input IN (SELECT value FROM json_each(:ids)))")
                    .bind_json("ids", &ids)
                    .run()
                    .await?;
                conn.sql("DELETE FROM project_input WHERE input IN (SELECT value FROM json_each(:ids))")
                    .bind_json("ids", &ids)
                    .run()
                    .await?;
                conn.sql("DELETE FROM input WHERE id IN (SELECT value FROM json_each(:ids))")
                    .bind_json("ids", &ids)
                    .run()
                    .await?;
                Ok(ids.len())
            }
            CatalogList::Items => {
                let used: FxHashSet<RecordId> = conn
                    .sql("SELECT DISTINCT catalog FROM project_item WHERE catalog IN (SELECT value FROM json_each(:ids))")
                    .bind_json("ids", &ids)
                    .all::<RecordId>()
                    .await?
                    .into_iter()
                    .collect();
                let free: Vec<RecordId> = ids.into_iter().filter(|id| !used.contains(id)).collect();
                if !free.is_empty() {
                    conn.sql("DELETE FROM item WHERE id IN (SELECT value FROM json_each(:free))")
                        .bind_json("free", &free)
                        .run()
                        .await?;
                }
                Ok(free.len())
            }
            CatalogList::Indices => {
                let codes: Vec<String> = conn
                    .sql("SELECT code FROM unified_index WHERE id IN (SELECT value FROM json_each(:ids))")
                    .bind_json("ids", &ids)
                    .all()
                    .await?;
                if !codes.is_empty() {
                    let code_set: FxHashSet<&str> = codes.iter().map(String::as_str).collect();
                    conn.sql("UPDATE input SET iu = NULL WHERE iu IN (SELECT value FROM json_each(:codes))")
                        .bind_json("codes", &codes)
                        .run()
                        .await?;
                    conn.sql("UPDATE project_footer SET iu = NULL WHERE iu IN (SELECT value FROM json_each(:codes))")
                        .bind_json("codes", &codes)
                        .run()
                        .await?;
                    let monomials: Vec<(RecordId, Vec<String>)> = conn.sql("SELECT id, codes FROM project_monomial").all().await?;
                    for (mid, mcodes) in monomials {
                        let kept: Vec<String> = mcodes.iter().filter(|c| !code_set.contains(c.as_str())).cloned().collect();
                        if kept.len() != mcodes.len() {
                            if kept.is_empty() {
                                conn.sql("DELETE FROM project_monomial WHERE id = :id").bind("id", &mid).run().await?;
                            } else {
                                conn.sql("UPDATE project_monomial SET codes = :codes WHERE id = :id")
                                    .bind("codes", Json(&kept))
                                    .bind("id", &mid)
                                    .run()
                                    .await?;
                            }
                        }
                    }
                    let templates: Vec<(RecordId, Vec<serde_json::Value>)> = conn.sql("SELECT id, lines FROM footer_template").all().await?;
                    for (tid, mut lines) in templates {
                        let mut changed = false;
                        for line in &mut lines {
                            if let Some(obj) = line.as_object_mut()
                                && obj.get("iu").and_then(|v| v.as_str()).is_some_and(|c| code_set.contains(c))
                            {
                                obj.insert("iu".into(), serde_json::Value::Null);
                                changed = true;
                            }
                        }
                        if changed {
                            conn.sql("UPDATE footer_template SET lines = :lines WHERE id = :id")
                                .bind("lines", Json(&lines))
                                .bind("id", &tid)
                                .run()
                                .await?;
                        }
                    }
                    conn.sql("DELETE FROM unified_index_value WHERE code IN (SELECT value FROM json_each(:codes))")
                        .bind_json("codes", &codes)
                        .run()
                        .await?;
                    conn.sql("DELETE FROM unified_index_month WHERE month NOT IN (SELECT DISTINCT month FROM unified_index_value)")
                        .run()
                        .await?;
                }
                conn.sql("DELETE FROM unified_index WHERE id IN (SELECT value FROM json_each(:ids))")
                    .bind_json("ids", &ids)
                    .run()
                    .await?;
                Ok(ids.len())
            }
            CatalogList::Units => {
                let used: FxHashSet<RecordId> = conn
                    .sql(
                        "SELECT DISTINCT unit FROM input WHERE unit IN (SELECT value FROM json_each(:ids)) \
                         UNION \
                         SELECT DISTINCT unit FROM item WHERE unit IN (SELECT value FROM json_each(:ids))",
                    )
                    .bind_json("ids", &ids)
                    .all::<RecordId>()
                    .await?
                    .into_iter()
                    .collect();
                let free: Vec<RecordId> = ids.into_iter().filter(|id| !used.contains(id)).collect();
                if !free.is_empty() {
                    conn.sql("DELETE FROM unit WHERE id IN (SELECT value FROM json_each(:free))")
                        .bind_json("free", &free)
                        .run()
                        .await?;
                }
                Ok(free.len())
            }
            CatalogList::Bars => {
                conn.sql("DELETE FROM steel_bar WHERE id IN (SELECT value FROM json_each(:ids))")
                    .bind_json("ids", &ids)
                    .run()
                    .await?;
                Ok(ids.len())
            }
        })
        .await
}

/// Breakdown of unused catalog rows removed by «Limpiar BD».
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CleanReport {
    pub inputs: usize,
    pub items: usize,
    pub indices: usize,
    pub units: usize,
}

impl CleanReport {
    pub fn total(&self) -> usize {
        self.inputs + self.items + self.indices + self.units
    }
}

#[derive(Deserialize)]
struct TemplateLineIu {
    iu: Option<String>,
}

/// Deletes every dead/orphan row and unused catalog entry in one atomic transaction, returning
/// the breakdown of how many catalog entries left. Order guarantees referential integrity:
/// 1. Orphaned child rows (missing project, missing item/input, or unused subitems).
/// 2. Unused `project_input` rows not referenced by any `project_acu`.
/// 3. Unused `input`, `item`, `unified_index_month`, `unified_index`, and `unit` catalog entries.
pub async fn clean_catalogs(connection: &Conn) -> Result<CleanReport, DbError> {
    connection
        .tx(async |conn| {
            // 1. Purge any child rows whose parent project no longer exists.
            for table in [
                "project_sub",
                "project_acu",
                "project_item",
                "project_input",
                "project_overhead",
                "project_footer",
                "project_monomial",
                "project_task",
                "ai_message",
            ] {
                conn.sql(format!("DELETE FROM {table} WHERE project IS NOT NULL AND project NOT IN (SELECT id FROM projects)"))
                    .run()
                    .await?;
            }
            // 2. Purge dangling links in ACU, subitems, and schedule tasks.
            conn.sql(
                "DELETE FROM project_sub WHERE src NOT IN (SELECT id FROM project_item) \
                 OR dst NOT IN (SELECT id FROM project_item)",
            )
            .run()
            .await?;
            conn.sql(
                "DELETE FROM project_acu WHERE src NOT IN (SELECT id FROM project_item) \
                 OR dst NOT IN (SELECT id FROM project_input)",
            )
            .run()
            .await?;
            conn.sql("DELETE FROM project_task WHERE item NOT IN (SELECT id FROM project_item)")
                .run()
                .await?;
            // 3. Purge unused `project_input` rows (no ACU points to them), freeing their catalog `input`.
            conn.sql("DELETE FROM project_input WHERE id NOT IN (SELECT DISTINCT dst FROM project_acu)")
                .run()
                .await?;

            // 4. Purge unused master catalog rows in dependency order.
            let inputs = conn
                .sql("DELETE FROM input WHERE id NOT IN (SELECT DISTINCT input FROM project_input)")
                .run()
                .await? as usize;
            let items = conn
                .sql("DELETE FROM item WHERE id NOT IN (SELECT DISTINCT catalog FROM project_item WHERE catalog IS NOT NULL)")
                .run()
                .await? as usize;
            conn.sql("DELETE FROM unified_index_month WHERE month NOT IN (SELECT DISTINCT month FROM unified_index_value)")
                .run()
                .await?;

            // An index stays while an input, a pie line, a pie template or a saved monomial names
            // it, or while it has values (an imported table waits for its inputs).
            let mut used_codes: FxHashSet<String> = conn
                .sql(
                    "SELECT DISTINCT iu FROM input WHERE iu IS NOT NULL \
                     UNION SELECT DISTINCT iu FROM project_footer WHERE iu IS NOT NULL \
                     UNION SELECT DISTINCT code FROM unified_index_value",
                )
                .all::<String>()
                .await?
                .into_iter()
                .collect();
            let templates: Vec<Vec<TemplateLineIu>> = conn.sql("SELECT lines FROM footer_template").all().await?;
            for lines in templates {
                for line in lines {
                    if let Some(iu) = line.iu {
                        used_codes.insert(iu);
                    }
                }
            }
            let monomials: Vec<Vec<String>> = conn.sql("SELECT codes FROM project_monomial").all().await?;
            for codes in monomials {
                used_codes.extend(codes);
            }
            let indices = if used_codes.is_empty() {
                conn.sql("DELETE FROM unified_index").run().await? as usize
            } else {
                let kept: Vec<String> = used_codes.into_iter().collect();
                conn.sql("DELETE FROM unified_index WHERE code NOT IN (SELECT value FROM json_each(:codes))")
                    .bind_json("codes", &kept)
                    .run()
                    .await? as usize
            };

            let units = conn
                .sql(
                    "DELETE FROM unit WHERE id NOT IN (\
                       SELECT DISTINCT unit FROM input WHERE unit IS NOT NULL \
                       UNION \
                       SELECT DISTINCT unit FROM item WHERE unit IS NOT NULL\
                     )",
                )
                .run()
                .await? as usize;

            Ok(CleanReport { inputs, items, indices, units })
        })
        .await
}
