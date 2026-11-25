//! What the app knows about a part of the budget, gathered once for the assistants: one
//! partida (`ItemContext`: measurements, ACU, specifications) or the whole sheet
//! (`BudgetContext`). The loaded snapshot gives the rows, titles, ACU and inputs; SurrealDB adds
//! the project's location and the same partida in other projects, found through an index.

use crate::comun::RecordId;
use crate::comun::Rule;
use surrealdb::types::{RecordIdKey, SurrealValue};

use crate::comun::DbError;
pub use crate::presupuesto::format::display_code as shown;
use crate::presupuesto::{BudgetRepository, BudgetSnapshot, Measurement, PERCENT_OF_LABOR, ProjectInput};
use rustc_hash::FxHashMap;

/// One input line of an ACU, as the assistant reads it.
#[derive(Clone, Debug, SurrealValue)]
pub struct AcuLine {
    pub input: String,
    pub kind: String,
    pub unit: String,
    pub quantity: f64,
    pub crew: f64,
    pub waste: f64,
}

/// The same partida in another project.
#[derive(Clone, Debug, SurrealValue)]
pub struct SimilarItem {
    pub project: String,
    pub unit: String,
    pub productivity: f64,
    pub quantities: Vec<Measurement>,
    pub acu: Vec<AcuLine>,
}

/// An input of this project with its price.
#[derive(Clone, Debug)]
pub struct InputLine {
    pub name: String,
    pub kind: String,
    pub unit: String,
    pub price: f64,
}

#[derive(Clone, Debug, SurrealValue)]
struct ProjectPlace {
    name: String,
    district: String,
    province: String,
    department: String,
}

#[derive(Clone, Debug)]
pub struct ItemContext {
    pub id: RecordId,
    /// `projects:…`, as the assistant reads it.
    pub project_id: String,
    pub project: String,
    /// "Distrito, Provincia, Departamento" as far as it is filled in.
    pub place: String,
    /// The titles that contain the row, outermost first, e.g. "1.5 CONCRETO ARMADO".
    pub titles: Vec<String>,
    pub code: String,
    pub name: String,
    pub unit: String,
    pub is_title: bool,
    pub specs: String,
    pub productivity: f64,
    pub hours: f64,
    pub quantities: Vec<Measurement>,
    /// In the order the ACU shows them; the assistant numbers them from 1.
    pub acu: Vec<AcuLine>,
    pub inputs: Vec<InputLine>,
    pub similar: Vec<SimilarItem>,
}

/// One row of the sheet for the general assistant.
#[derive(Clone, Debug)]
pub struct SheetLine {
    /// `project_item:…`, as the assistant reads it.
    pub id: String,
    pub code: String,
    pub is_title: bool,
    pub name: String,
    pub unit: String,
    pub quantity: f64,
    pub unit_cost: f64,
    pub total: f64,
    pub measured: bool,
    pub analysed: bool,
}

#[derive(Clone, Debug)]
pub struct BudgetContext {
    pub project_id: String,
    pub project: String,
    pub place: String,
    pub rows: Vec<SheetLine>,
    pub direct_cost: f64,
}

/// What another project pays for a catalog input.
#[derive(Clone, Debug, SurrealValue)]
struct OtherPrice {
    input: RecordId,
    project: String,
    price: f64,
}

/// An input of this project as the inputs assistant reads it.
#[derive(Clone, Debug)]
pub struct InputRow {
    pub id: RecordId,
    pub name: String,
    pub kind: String,
    pub unit: String,
    pub price: f64,
    /// ACU rows of this project that use it.
    pub uses: usize,
    /// Up to five other projects and their price for the same catalog input.
    pub others: Vec<(String, f64)>,
}

#[derive(Clone, Debug)]
pub struct InputsContext {
    pub project_id: String,
    pub project: String,
    pub place: String,
    /// The assistant numbers them from 1, and reads its changes back by that number.
    pub rows: Vec<InputRow>,
}
/// `table:key`, the way SurrealDB writes a record id.
pub fn record_text(id: &RecordId) -> String {
    let key = match &id.key {
        RecordIdKey::String(key) => key.clone(),
        RecordIdKey::Number(key) => key.to_string(),
        other => format!("{other:?}"),
    };
    format!("{}:{key}", id.table.as_str())
}

/// How many ACU rows each record uses: one pass instead of a search per row, no id copied.
fn count_by<'a>(ids: impl Iterator<Item = &'a RecordId>) -> FxHashMap<&'a RecordId, usize> {
    let mut counts = FxHashMap::default();
    for id in ids {
        *counts.entry(id).or_insert(0) += 1;
    }
    counts
}

/// The key of a fixed input type (`labor`, `material`...).
pub fn type_key(id: &RecordId) -> &str {
    match &id.key {
        RecordIdKey::String(key) => key.as_str(),
        _ => "",
    }
}

/// Whether an ACU row of this type and unit is priced by crew (labor and equipment).
pub fn uses_crew(type_key: &str, unit: &str) -> bool {
    matches!(type_key, "labor" | "equipment") && unit != PERCENT_OF_LABOR
}

impl BudgetRepository {
    async fn place(&self) -> Result<(String, String), DbError> {
        let place: Option<ProjectPlace> = self
            .connection
            .query("SELECT name, district ?? '' AS district, province ?? '' AS province, department ?? '' AS department FROM ONLY $project;")
            .bind(("project", self.project.clone()))
            .await?
            .check()?
            .take(0)?;
        Ok(place
            .map(|p| {
                let parts = [p.district, p.province, p.department];
                (p.name, parts.into_iter().filter(|s| !s.trim().is_empty()).collect::<Vec<_>>().join(", "))
            })
            .unwrap_or_default())
    }

    pub async fn item_context(&self, snapshot: &BudgetSnapshot, item: &RecordId) -> Result<ItemContext, DbError> {
        let row = snapshot.items.iter().find(|i| &i.id == item).ok_or(Rule::Gone(crate::comun::rule::Thing::Item))?;
        let titles =
            row.code.match_indices('.').filter_map(|(end, _)| snapshot.items.iter().find(|t| t.code == row.code[..end])).map(|title| format!("{} {}", shown(&title.code), title.item)).collect();
        let inputs_by_id: FxHashMap<&RecordId, &ProjectInput> = snapshot.inputs.iter().map(|input| (&input.id, input)).collect();
        let acu = snapshot
            .acus
            .iter()
            .filter(|line| &line.item_id == item)
            .filter_map(|line| {
                let input = inputs_by_id.get(&line.input_id)?;
                Some(AcuLine {
                    input: input.name.clone(),
                    kind: input.type_name.clone(),
                    unit: input.unit_name.clone(),
                    quantity: line.quantity.get(),
                    crew: line.crew_size.get(),
                    waste: line.waste.get(),
                })
            })
            .collect();
        let inputs = snapshot.inputs.iter().map(|input| InputLine { name: input.name.clone(), kind: input.type_name.clone(), unit: input.unit_name.clone(), price: input.price.get() }).collect();
        let mut response = self.connection.query(include_str!("queries/context.surql")).bind(("project", self.project.clone())).bind(("key", row.item.trim().to_lowercase())).await?.check()?;
        let place: Option<ProjectPlace> = response.take(0)?;
        let similar: Vec<SimilarItem> = response.take(1)?;
        let (project, place) = place
            .map(|p| {
                let parts = [p.district, p.province, p.department];
                (p.name, parts.into_iter().filter(|s| !s.trim().is_empty()).collect::<Vec<_>>().join(", "))
            })
            .unwrap_or_default();
        Ok(ItemContext {
            id: item.clone(),
            project_id: record_text(&self.project),
            project,
            place,
            titles,
            code: shown(&row.code),
            name: row.item.clone(),
            unit: row.unit.clone(),
            is_title: row.is_title(),
            specs: row.specs.clone(),
            productivity: row.productivity.get(),
            hours: row.hours_per_day.get(),
            quantities: row.quantities.clone(),
            acu,
            inputs,
            similar,
        })
    }

    pub async fn inputs_context(&self, snapshot: &BudgetSnapshot) -> Result<InputsContext, DbError> {
        let (project, place) = self.place().await?;
        let catalog: Vec<RecordId> = snapshot.inputs.iter().map(|input| input.input.clone()).collect();
        // One indexed lookup per input (`idx_project_input_input`) instead of a scan of every project.
        let others: Vec<OtherPrice> = self
            .connection
            .query("RETURN array::flatten($inputs.map(|$i| (SELECT input, project.name AS project, type::float(price) AS price FROM project_input WHERE input = $i AND project != $project LIMIT 5)));")
            .bind(("inputs", catalog))
            .bind(("project", self.project.clone()))
            .await?
            .check()?
            .take(0)?;
        let uses = count_by(snapshot.acus.iter().map(|acu| &acu.input_id));
        let mut others_of: FxHashMap<&RecordId, Vec<(String, f64)>> = FxHashMap::default();
        for other in &others {
            others_of.entry(&other.input).or_default().push((other.project.clone(), other.price));
        }
        let rows = snapshot
            .inputs
            .iter()
            .map(|input| InputRow {
                id: input.id.clone(),
                name: input.name.clone(),
                kind: input.type_name.clone(),
                unit: input.unit_name.clone(),
                price: input.price.get(),
                uses: uses.get(&input.id).copied().unwrap_or(0),
                others: others_of.get(&input.input).cloned().unwrap_or_default(),
            })
            .collect();
        Ok(InputsContext { project_id: record_text(&self.project), project, place, rows })
    }
    pub async fn budget_context(&self, snapshot: &BudgetSnapshot) -> Result<BudgetContext, DbError> {
        let (project, place) = self.place().await?;
        let (titles, direct_cost) = snapshot.totals();
        let analysed = count_by(snapshot.acus.iter().map(|acu| &acu.item_id));
        let rows = snapshot
            .items
            .iter()
            .map(|item| SheetLine {
                id: record_text(&item.id),
                code: shown(&item.code),
                is_title: item.is_title(),
                name: item.item.clone(),
                unit: item.unit.clone(),
                quantity: item.total_quantity.get(),
                unit_cost: item.unit_cost.get(),
                total: if item.is_title() { titles.get(&item.code).copied().unwrap_or_default() } else { item.total_cost.get() },
                measured: !item.quantities.is_empty(),
                analysed: analysed.contains_key(&item.id),
            })
            .collect();
        Ok(BudgetContext { project_id: record_text(&self.project), project, place, rows, direct_cost })
    }
}
