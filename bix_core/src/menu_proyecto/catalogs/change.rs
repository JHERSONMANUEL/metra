//! Changes to the catalogs, from the catalogs screen: each one reaches every project of the
//! database, which the screen says before it is made. A catalog stays one row per name: a name
//! another row already has is refused (`Rule::CatalogTaken`), never repeated.

use surrealdb::{Surreal, engine::any::Any};

use crate::comun::RecordId;

use super::CatalogList;
use crate::comun::{
    DbError,
    error::checked,
    rule::{Field, Rule},
};
use crate::presupuesto::change::{SAVE_BAR, bar_fields, check_id, checked_index, input_text, item_text, required};
use crate::presupuesto::formula::index_code;
use crate::presupuesto::formula::indices::{IndexImport, WRITE_IMPORT};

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

/// Makes `change` in one transaction; returns how many rows a delete or a replace took (zero
/// otherwise).
pub async fn change_catalog(connection: &Surreal<Any>, change: CatalogChange) -> Result<usize, DbError> {
    let text = |value: &str| value.trim().to_owned();
    let query = match change {
        CatalogChange::SaveInput { id, name, unit, kind, index } => {
            check_id(id.as_ref(), "input")?;
            check_id(Some(&kind), "input_type")?;
            input_text(&name, &unit)?;
            let index = checked_index(index.as_deref())?;
            connection.query(transaction(include_str!("save_input.surql"))).bind(("id", id)).bind(("name", text(&name))).bind(("unit", text(&unit))).bind(("kind", kind)).bind(("index", index))
        }
        CatalogChange::SaveItem { id, name, unit } => {
            check_id(id.as_ref(), "item")?;
            item_text(&name, &unit)?;
            let unit = Some(text(&unit)).filter(|unit| !unit.is_empty());
            connection.query(transaction(include_str!("save_item.surql"))).bind(("id", id)).bind(("name", text(&name))).bind(("unit", unit))
        }
        CatalogChange::SaveIndex { id, code, name } => {
            check_id(id.as_ref(), "unified_index")?;
            required(&name, Field::IndexName, 120)?;
            let code = match id {
                Some(_) => code,
                None => index_code(code.trim()).ok_or_else(|| Rule::BadIndex(code.clone()))?,
            };
            connection.query(transaction(include_str!("save_index.surql"))).bind(("id", id)).bind(("code", code)).bind(("name", text(&name)))
        }
        CatalogChange::SaveUnit { id, name } => {
            check_id(id.as_ref(), "unit")?;
            required(&name, Field::Unit, 32)?;
            connection.query(transaction(include_str!("save_unit.surql"))).bind(("id", id)).bind(("name", text(&name)))
        }
        CatalogChange::SaveBar { id, name, diameter, weight, hook, splice } => {
            check_id(id.as_ref(), "steel_bar")?;
            bar_fields(&name, diameter, weight, hook, splice)?;
            connection.query(transaction(SAVE_BAR)).bind(("id", id)).bind(("name", text(&name))).bind(("diameter", diameter)).bind(("weight", weight)).bind(("hook", hook)).bind(("splice", splice))
        }
        CatalogChange::Replace { list, from, to } => return super::replace::replace(connection, list, from, to).await,
        CatalogChange::ImportIndices(import) => {
            import.check()?;
            let (codes, months) = (import.codes(), import.months());
            let query = connection.query(transaction(WRITE_IMPORT)).bind(("names", import.names)).bind(("values", import.values)).bind(("months", months));
            checked(query.await?)?;
            return Ok(codes);
        }
        CatalogChange::Delete { list, ids } => {
            if ids.is_empty() {
                return Ok(0);
            }
            ids.iter().try_for_each(|id| check_id(Some(id), list.table()))?;
            let body = match list {
                CatalogList::Inputs => include_str!("delete_inputs.surql"),
                CatalogList::Items => include_str!("delete_items.surql"),
                CatalogList::Indices => include_str!("delete_indices.surql"),
                CatalogList::Units => include_str!("delete_units.surql"),
                CatalogList::Bars => "DELETE $ids; RETURN array::len($ids);",
            };
            let mut response = checked(connection.query(transaction(body)).bind(("ids", ids)).await?)?;
            // The count is what the body returns last, before the COMMIT.
            let last = response.num_statements() - 2;
            let left: Option<usize> = response.take(last)?;
            return Ok(left.unwrap_or(0));
        }
    };
    checked(query.await?)?;
    Ok(0)
}

/// Deletes every catalog row nothing uses, in one transaction (`clean.surql`), and returns how
/// many left. Reads the whole lists, not a page, so «Limpiar BD» reaches all the garbage.
pub async fn clean_catalogs(connection: &Surreal<Any>) -> Result<usize, DbError> {
    let mut response = checked(connection.query(transaction(include_str!("clean.surql"))).await?)?;
    // The count is what the body returns last, before the COMMIT.
    let last = response.num_statements() - 2;
    let left: Option<usize> = response.take(last)?;
    Ok(left.unwrap_or(0))
}

fn transaction(body: &str) -> String {
    format!("BEGIN TRANSACTION;\n{body}\nCOMMIT TRANSACTION;")
}
