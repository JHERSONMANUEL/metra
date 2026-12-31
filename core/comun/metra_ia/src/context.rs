//! What the app knows about a part of the budget, gathered once for the assistants: one
//! partida (`ItemContext`: measurements, ACU, specifications) or the whole sheet
//! (`BudgetContext`). The loaded snapshot gives the rows, titles, ACU and inputs; the database
//! adds the project's location and the same partida in other projects, found through an index.

use metra_comun::{DbError, RecordId, Rule, rule::Thing};
use metra_datos::{BudgetRepository, BudgetSnapshot, Measurement, ProjectInput, format::display_code as shown, is_percent_of_labor};
use rustc_hash::FxHashMap;
use serde::Deserialize;

/// One input line of an ACU, as the assistant reads it.
#[derive(Clone, Debug)]
pub struct AcuLine {
    pub input: String,
    pub kind: String,
    pub unit: String,
    pub quantity: f64,
    pub crew: f64,
    pub waste: f64,
}

/// The same partida in another project.
#[derive(Clone, Debug)]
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

#[derive(Deserialize)]
struct ProjectPlace {
    name: String,
    district: String,
    province: String,
    department: String,
}

impl ProjectPlace {
    fn into_name_and_place(self) -> (String, String) {
        let mut place = String::new();
        for part in [self.district, self.province, self.department] {
            if !part.trim().is_empty() {
                if !place.is_empty() {
                    place.push_str(", ");
                }
                place.push_str(&part);
            }
        }
        (self.name, place)
    }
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

/// `table:key`, the way the database writes a record id.
pub fn record_text(id: &RecordId) -> String {
    id.text()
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
    id.key_str()
}

/// Whether an ACU row of this type and unit is priced by crew (labor and equipment), as the
/// budget prices it (`InputType::priced_by_crew`), from the type's key.
pub fn uses_crew(type_key: &str, unit: &str) -> bool {
    matches!(type_key, "labor" | "equipment") && !is_percent_of_labor(unit)
}

/// The project's name and where it is.
async fn place(repo: &BudgetRepository) -> Result<(String, String), DbError> {
    let conn = repo.scoped().await?;
    let place: Option<ProjectPlace> = conn
        .sql(
            "SELECT coalesce(nullif(trim(project_name), ''), reference_name) AS name, ifnull(district, '') AS district, ifnull(province, '') AS province, ifnull(department, '') AS department \
             FROM projects WHERE id = :project LIMIT 1",
        )
        .bind("project", repo.project_id())
        .one()
        .await?;
    Ok(place.map(ProjectPlace::into_name_and_place).unwrap_or_default())
}

/// The same partida in another project, with the row it was read from.
#[derive(Deserialize)]
struct SimilarRow {
    src: RecordId,
    project: String,
    unit: String,
    productivity: f64,
    quantities: Vec<Measurement>,
}

/// One ACU row of a similar partida.
#[derive(Deserialize)]
struct SimilarAcu {
    src: RecordId,
    input: String,
    kind: String,
    unit: String,
    quantity: f64,
    crew: f64,
    waste: f64,
}

/// One partida with what the assistants read of it.
pub async fn item_context(repo: &BudgetRepository, snapshot: &BudgetSnapshot, item: &RecordId) -> Result<ItemContext, DbError> {
    let row = snapshot.items.iter().find(|i| &i.id == item).ok_or(Rule::Gone(Thing::Item))?;
    let titles = row.code.match_indices('.').filter_map(|(end, _)| snapshot.items.iter().find(|t| t.code == row.code[..end])).map(|title| format!("{} {}", shown(&title.code), title.item)).collect();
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
    let conn = repo.scoped().await?;
    let place: Option<ProjectPlace> = conn
        .sql(
            "SELECT coalesce(nullif(trim(project_name), ''), reference_name) AS name, ifnull(district, '') AS district, ifnull(province, '') AS province, ifnull(department, '') AS department \
             FROM projects WHERE id = :project LIMIT 1",
        )
        .bind("project", repo.project_id())
        .one()
        .await?;
    // The same partida in other projects (indexed key): how it was measured and analysed there.
    // Their prices are not read: each project keeps its own.
    let rows: Vec<SimilarRow> = conn
        .sql(
            "SELECT pi.id AS src, p.reference_name AS project, ifnull(pi.unit, '') AS unit, pi.productivity AS productivity, pi.quantities AS quantities \
             FROM project_item pi JOIN projects p ON p.id = pi.project \
             WHERE pi.key = :key AND pi.project != :project AND pi.kind = 'item' LIMIT 5",
        )
        .bind("project", repo.project_id())
        .bind("key", metra_comun::texto::key(&row.item))
        .all()
        .await?;
    let mut acus: FxHashMap<RecordId, Vec<AcuLine>> = FxHashMap::default();
    if !rows.is_empty() {
        let sources: Vec<&RecordId> = rows.iter().map(|row| &row.src).collect();
        let lines: Vec<SimilarAcu> = conn
            .sql(
                "SELECT a.src AS src, i.name AS input, t.name AS kind, u.name AS unit, a.quantity AS quantity, \
                 a.crew_size AS crew, ifnull(a.waste, 0) AS waste \
                 FROM project_acu a \
                 JOIN project_input pi ON pi.id = a.dst \
                 JOIN input i ON i.id = pi.input \
                 JOIN unit u ON u.id = i.unit \
                 JOIN input_type t ON t.id = i.input_type \
                 WHERE a.src IN (SELECT value FROM json_each(:sources)) \
                 ORDER BY i.name",
            )
            .bind_json("sources", &sources)
            .all()
            .await?;
        for line in lines {
            acus.entry(line.src).or_default().push(AcuLine { input: line.input, kind: line.kind, unit: line.unit, quantity: line.quantity, crew: line.crew, waste: line.waste });
        }
    }
    let similar = rows
        .into_iter()
        .map(|row| SimilarItem { project: row.project, unit: row.unit, productivity: row.productivity, quantities: row.quantities, acu: acus.remove(&row.src).unwrap_or_default() })
        .collect();
    let (project, place) = place.map(ProjectPlace::into_name_and_place).unwrap_or_default();
    Ok(ItemContext {
        id: item.clone(),
        project_id: record_text(repo.project_id()),
        project,
        place,
        titles,
        code: shown(&row.code),
        name: row.item.clone(),
        unit: row.unit.clone(),
        is_title: row.is_title(),
        specs: if row.specs.is_empty() {
            metra_datos::load::read_item_specs(&conn, item).await.unwrap_or_default()
        } else {
            row.specs.clone()
        },
        productivity: row.productivity.get(),
        hours: row.hours_per_day.get(),
        quantities: row.quantities.clone(),
        acu,
        inputs,
        similar,
    })
}

/// The project's inputs, with their prices in other projects.
pub async fn inputs_context(repo: &BudgetRepository, snapshot: &BudgetSnapshot) -> Result<InputsContext, DbError> {
    let (project, place) = place(repo).await?;
    let catalog: Vec<RecordId> = snapshot.inputs.iter().map(|input| input.input.clone()).collect();
    // Single batched query using `idx_project_input_input` instead of an N+1 loop over all inputs.
    let mut others_of: FxHashMap<RecordId, Vec<(String, f64)>> = FxHashMap::default();
    if !catalog.is_empty() {
        let conn = repo.scoped().await?;
        let pairs: Vec<(RecordId, String, f64)> = conn
            .sql(
                "SELECT input, project, price FROM ( \
                   SELECT pi.input, p.reference_name AS project, pi.price AS price, \
                          ROW_NUMBER() OVER (PARTITION BY pi.input ORDER BY p.reference_name) AS rn \
                   FROM project_input pi \
                   JOIN projects p ON p.id = pi.project \
                   WHERE pi.input IN (SELECT value FROM json_each(:inputs)) AND pi.project != :project \
                 ) WHERE rn <= 5",
            )
            .bind_json("inputs", &catalog)
            .bind("project", repo.project_id())
            .all()
            .await?;
        for (inp, proj, price) in pairs {
            others_of.entry(inp).or_default().push((proj, price));
        }
    }
    let uses = count_by(snapshot.acus.iter().map(|acu| &acu.input_id));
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
            others: others_of.remove(&input.input).unwrap_or_default(),
        })
        .collect();
    Ok(InputsContext { project_id: record_text(repo.project_id()), project, place, rows })
}

/// The whole sheet, one line per row.
pub async fn budget_context(repo: &BudgetRepository, snapshot: &BudgetSnapshot) -> Result<BudgetContext, DbError> {
    let (project, place) = place(repo).await?;
    let (titles, direct_cost) = snapshot.totals();
    let analysed = count_by(snapshot.acus.iter().map(|acu| &acu.item_id).chain(snapshot.subs.iter().map(|sub| &sub.item_id)));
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
            total: if item.is_title() { titles.get(item.code.as_str()).copied().unwrap_or_default() } else { item.total_cost.get() },
            measured: !item.quantities.is_empty() || !item.steel.is_empty(),
            analysed: analysed.contains_key(&item.id),
        })
        .collect();
    Ok(BudgetContext { project_id: record_text(repo.project_id()), project, place, rows, direct_cost })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn reads_budget_item_and_inputs_context_with_other_projects() {
        let path = metra_comun::test_path("ai_context");
        let (db, conn) = metra_comun::db::Conn::open_file(path.to_str().unwrap()).await.unwrap();
        std::mem::forget(db);
        metra_comun::schema::initialize_fresh(&conn).await.unwrap();

        let p1 = RecordId::new("projects", "p1");
        let p2 = RecordId::new("projects", "p2");
        conn.sql("INSERT INTO projects (id, reference_name, district, province, department) VALUES (:id, :name, :d, :p, :dep)")
            .bind("id", &p1)
            .bind("name", "Escuela")
            .bind("d", "Miraflores")
            .bind("p", "Lima")
            .bind("dep", "Lima")
            .run()
            .await
            .unwrap();
        conn.sql("INSERT INTO projects (id, reference_name) VALUES (:id, :name)").bind("id", &p2).bind("name", "Hospital").run().await.unwrap();

        let u_bol = RecordId::new("unit", "bol");
        conn.sql("INSERT INTO unit (id, name) VALUES (:id, :name)").bind("id", &u_bol).bind("name", "bol").run().await.unwrap();
        let inp = RecordId::new("input", "cemento");
        conn.sql("INSERT INTO input (id, name, unit, input_type, key, folded) VALUES (:id, :name, :u, :t, :k, :f)")
            .bind("id", &inp)
            .bind("name", "Cemento Portland")
            .bind("u", &u_bol)
            .bind("t", "input_type:material")
            .bind("k", "cemento portland")
            .bind("f", "cemento portland")
            .run()
            .await
            .unwrap();

        let pi1 = RecordId::new("project_input", "pi1");
        let pi2 = RecordId::new("project_input", "pi2");
        conn.sql("INSERT INTO project_input (id, project, input, price) VALUES (:id, :p, :i, :pr)").bind("id", &pi1).bind("p", &p1).bind("i", &inp).bind("pr", 30.0).run().await.unwrap();
        conn.sql("INSERT INTO project_input (id, project, input, price) VALUES (:id, :p, :i, :pr)").bind("id", &pi2).bind("p", &p2).bind("i", &inp).bind("pr", 32.5).run().await.unwrap();

        let title = RecordId::new("project_item", "t1");
        let item1 = RecordId::new("project_item", "i1");
        let item2 = RecordId::new("project_item", "i2");
        conn.sql("INSERT INTO project_item (id, project, item, key, kind, code) VALUES (:id, :p, :n, :k, 'title', '01')")
            .bind("id", &title)
            .bind("p", &p1)
            .bind("n", "ESTRUCTURAS")
            .bind("k", "estructuras")
            .run()
            .await
            .unwrap();
        conn.sql("INSERT INTO project_item (id, project, item, key, kind, code, parent, unit, productivity, total_quantity) VALUES (:id, :p, :n, :k, 'item', '01.01', :par, 'm3', 20.0, 10.0)")
            .bind("id", &item1)
            .bind("p", &p1)
            .bind("n", "Concreto f'c=210")
            .bind("k", "concreto f'c=210")
            .bind("par", &title)
            .run()
            .await
            .unwrap();
        conn.sql("INSERT INTO project_item (id, project, item, key, kind, code, unit, productivity, total_quantity) VALUES (:id, :p, :n, :k, 'item', '01', 'm3', 18.0, 5.0)")
            .bind("id", &item2)
            .bind("p", &p2)
            .bind("n", "Concreto f'c=210")
            .bind("k", "concreto f'c=210")
            .run()
            .await
            .unwrap();

        conn.sql("INSERT INTO project_acu (id, src, dst, project, quantity) VALUES (:id, :s, :d, :p, :q)")
            .bind("id", RecordId::new("project_acu", "a1"))
            .bind("s", &item1)
            .bind("d", &pi1)
            .bind("p", &p1)
            .bind("q", 9.0)
            .run()
            .await
            .unwrap();
        conn.sql("INSERT INTO project_acu (id, src, dst, project, quantity) VALUES (:id, :s, :d, :p, :q)")
            .bind("id", RecordId::new("project_acu", "a2"))
            .bind("s", &item2)
            .bind("d", &pi2)
            .bind("p", &p2)
            .bind("q", 9.5)
            .run()
            .await
            .unwrap();

        let repo = BudgetRepository::open(conn, "Escuela").await.unwrap();
        let snapshot = repo.load().await.unwrap();

        let budget = budget_context(&repo, &snapshot).await.unwrap();
        assert_eq!(budget.project, "Escuela");
        assert_eq!(budget.place, "Miraflores, Lima, Lima");
        assert_eq!(budget.rows.len(), 2);
        assert!(budget.rows[1].analysed);

        let item = item_context(&repo, &snapshot, &item1).await.unwrap();
        assert_eq!(item.titles, vec!["1 ESTRUCTURAS"]);
        assert_eq!(item.acu.len(), 1);
        assert_eq!(item.similar.len(), 1);
        assert_eq!(item.similar[0].project, "Hospital");
        assert_eq!(item.similar[0].acu.len(), 1);
        assert_eq!(item.similar[0].acu[0].quantity, 9.5);

        let inputs = inputs_context(&repo, &snapshot).await.unwrap();
        assert_eq!(inputs.rows.len(), 1);
        assert_eq!(inputs.rows[0].uses, 1);
        assert_eq!(inputs.rows[0].others, vec![("Hospital".to_string(), 32.5)]);
    }
}
