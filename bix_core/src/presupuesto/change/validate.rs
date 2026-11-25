//! Field checks shared by the budget's changes and the catalogs: lengths, numbers that cannot
//! be negative, ids of the right table, unified index codes.

use crate::comun::RecordId;

use super::nonnegative;
use crate::comun::{
    DbError,
    rule::{Field, Rule},
};
use crate::presupuesto::formula::index_code;

/// A template's name: trimmed, 1 to 120 characters.
pub(super) fn template_name(name: &str) -> Result<String, DbError> {
    let name = name.trim();
    required(name, Field::TemplateName, 120)?;
    Ok(name.to_owned())
}

/// A text of at most `max` characters, as the field's rule says.
pub(super) fn within(text: &str, field: Field, max: usize) -> Result<(), DbError> {
    if text.chars().count() > max {
        return Err(Rule::TooLong { field, max }.into());
    }
    Ok(())
}

/// A text the field cannot leave blank, of at most `max` characters.
pub(crate) fn required(text: &str, field: Field, max: usize) -> Result<(), DbError> {
    if text.trim().is_empty() {
        return Err(Rule::Empty(field).into());
    }
    within(text, field, max)
}

// The rules of each kind of text and number, written once: every change that takes one checks
// it through these.

/// Description and unit of a partida, a subpartida or a line of the gastos generales.
pub(crate) fn item_text(name: &str, unit: &str) -> Result<(), DbError> {
    required(name, Field::Description, 255)?;
    within(unit, Field::Unit, 32)
}

/// Name and unit of an input: it cannot go without a unit.
pub(crate) fn input_text(name: &str, unit: &str) -> Result<(), DbError> {
    required(name, Field::InputName, 255)?;
    required(unit, Field::Unit, 32)
}

/// A steel bar of the catalog: a name, and a diameter and a weight above zero. The budget's bars
/// catalog and the catalogs screen save it the same way (`SAVE_BAR`).
pub(crate) fn bar_fields(name: &str, diameter: f64, weight: f64, hook: f64, splice: f64) -> Result<(), DbError> {
    required(name, Field::BarName, 32)?;
    all_nonnegative([diameter, weight, hook, splice])?;
    if diameter == 0. || weight == 0. {
        return Err(Rule::BarWithoutWeight.into());
    }
    Ok(())
}

/// A text as stored: trimmed, and nothing when blank.
pub(super) fn optional(text: &str) -> Option<String> {
    let text = text.trim();
    (!text.is_empty()).then(|| text.to_owned())
}

pub(super) fn all_nonnegative(values: impl IntoIterator<Item = f64>) -> Result<(), DbError> {
    values.into_iter().try_for_each(nonnegative)
}

pub(super) fn positive_yield(productivity: f64) -> Result<(), DbError> {
    nonnegative(productivity)?;
    if productivity == 0. {
        return Err(Rule::YieldZero.into());
    }
    Ok(())
}

/// Where a new line goes: a position from 0, or none for the end.
pub(super) fn position(at: Option<i64>) -> Result<(), DbError> {
    if at.is_some_and(|at| at < 0) {
        return Err(Rule::Position.into());
    }
    Ok(())
}

pub(crate) fn check_id(id: Option<&RecordId>, table: &str) -> Result<(), DbError> {
    if id.is_some_and(|id| id.table.as_str() != table) {
        return Err(Rule::WrongType.into());
    }
    Ok(())
}

/// A unified index as stored (`7` → `07`), empty for none.
pub(crate) fn checked_index(text: Option<&str>) -> Result<Option<String>, DbError> {
    match text.map(str::trim).filter(|text| !text.is_empty()) {
        None => Ok(None),
        Some(text) => index_code(text).map(Some).ok_or_else(|| Rule::BadIndex(text.to_owned()).into()),
    }
}
