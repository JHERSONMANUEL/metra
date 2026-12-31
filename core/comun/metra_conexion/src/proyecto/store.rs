//! Projects: create, read, rename, delete and list by pages. `Project` (domain) knows nothing of
//! the database; `ProjectRecord` is its row in `projects`, and the two conversions below are the
//! only place where the fields are listed.

use serde::{Deserialize, Serialize};

use crate::proyecto::Project;
use metra_comun::{RecordId, Uuid, db::Conn, error::DbError};

/// A row of `projects`, as written and read.
#[derive(Deserialize, Serialize)]
struct ProjectRecord {
    name: String,
    project_name: Option<String>,
    folded: String,
    client: Option<String>,
    district: Option<String>,
    province: Option<String>,
    department: Option<String>,
    address: Option<String>,
    elaboration_date: Option<String>,
    start_date: Option<String>,
    end_date: Option<String>,
    status: Option<String>,
    term_days: Option<u32>,
}

impl From<Project> for ProjectRecord {
    fn from(project: Project) -> Self {
        let folded = project_folded(&project.name, project.project_name.as_deref(), project.client.as_deref());
        Self {
            name: project.name,
            project_name: project.project_name,
            folded,
            client: project.client,
            district: project.district,
            province: project.province,
            department: project.department,
            address: project.address,
            elaboration_date: project.elaboration_date,
            start_date: project.start_date,
            end_date: project.end_date,
            status: project.status,
            term_days: project.term_days,
        }
    }
}

impl From<ProjectRecord> for Project {
    fn from(row: ProjectRecord) -> Self {
        Self {
            name: row.name,
            project_name: row.project_name,
            client: row.client,
            district: row.district,
            province: row.province,
            department: row.department,
            address: row.address,
            elaboration_date: row.elaboration_date,
            start_date: row.start_date,
            end_date: row.end_date,
            status: row.status,
            term_days: row.term_days,
            budget_total: None,
        }
    }
}

/// A project as read: its own fields plus `budget_total`, the budget's mirror for the list.
/// Kept apart from `ProjectRecord` so writing a project never touches that mirror.
#[derive(Deserialize)]
struct ProjectRow {
    name: String,
    project_name: Option<String>,
    client: Option<String>,
    district: Option<String>,
    province: Option<String>,
    department: Option<String>,
    address: Option<String>,
    elaboration_date: Option<String>,
    start_date: Option<String>,
    end_date: Option<String>,
    status: Option<String>,
    term_days: Option<u32>,
    budget_total: Option<f64>,
}

impl From<ProjectRow> for Project {
    fn from(row: ProjectRow) -> Self {
        Self {
            name: row.name,
            project_name: row.project_name,
            client: row.client,
            district: row.district,
            province: row.province,
            department: row.department,
            address: row.address,
            elaboration_date: row.elaboration_date,
            start_date: row.start_date,
            end_date: row.end_date,
            status: row.status,
            term_days: row.term_days,
            budget_total: row.budget_total,
        }
    }
}

const PROJECT_COLUMNS: &str = "reference_name AS name, project_name, client, district, province, department, address, elaboration_date, start_date, end_date, status, term_days, budget_total";

/// A project name as stored: trimmed and within the length limit.
fn checked_name(name: &str) -> Result<String, DbError> {
    Ok(Project::new(name)?.name)
}

/// Accent-folded search key combining `reference_name`, `project_name` and `client`.
fn project_folded(name: &str, project_name: Option<&str>, client: Option<&str>) -> String {
    let mut joined = String::with_capacity(name.len() + project_name.map_or(0, str::len) + client.map_or(0, str::len) + 2);
    joined.push_str(name);
    if let Some(p) = project_name {
        joined.push(' ');
        joined.push_str(p);
    }
    if let Some(c) = client {
        joined.push(' ');
        joined.push_str(c);
    }
    metra_comun::texto::fold(&joined)
}

/// The row to write for `project`: validated, with its name trimmed and `folded` recomputed.
fn checked_record(project: Project) -> Result<ProjectRecord, DbError> {
    project.validate()?;
    let name = checked_name(&project.name)?;
    let folded = project_folded(&name, project.project_name.as_deref(), project.client.as_deref());
    Ok(ProjectRecord { name, folded, ..project.into() })
}

/// The id `table:key` of a clone of `original` (key `prefix_key`).
fn clone_id(table: &str, prefix: &str, original: &RecordId) -> RecordId {
    RecordId::new(table, format!("{prefix}_{}", original.key_str()))
}

/// The same JSON list or object with the ids of `field` pointed at their clones.
fn clone_json_ids(json: &str, field: &str, prefix: &str) -> String {
    let Ok(mut value) = serde_json::from_str::<serde_json::Value>(json) else {
        return json.to_owned();
    };
    if let Some(rows) = value.as_array_mut() {
        for row in rows {
            let Some(fields) = row.as_object_mut() else { continue };
            let Some(serde_json::Value::String(text)) = fields.get_mut(field) else { continue };
            if let Some(id) = RecordId::parse(text) {
                *text = clone_id(id.table.as_str(), prefix, &id).text();
            }
        }
    }
    value.to_string()
}

/// Replaces `old` with `new` inside a JSON list of strings, returning `Some` only when changed.
fn renamed(json: &str, old: &str, new: &str) -> Option<String> {
    let mut names: Vec<String> = serde_json::from_str(json).ok()?;
    let mut changed = false;
    for name in &mut names {
        if name == old {
            *name = new.to_owned();
            changed = true;
        }
    }
    changed.then(|| serde_json::to_string(&names).unwrap_or_else(|_| "[]".into()))
}

pub async fn create_project(db: &Conn, project: Project) -> Result<(), DbError> {
    let record = checked_record(project)?;
    db.sql(
        "INSERT INTO projects (id, reference_name, project_name, folded, client, district, province, department, address, elaboration_date, start_date, end_date, status, term_days) \
         VALUES (:id, :name, :project_name, :folded, :client, :district, :province, :department, :address, :elaboration_date, :start_date, :end_date, :status, :term_days)",
    )
    .bind("id", RecordId::new("projects", Uuid::new_v4()))
    .bind_struct(&record)
    .run()
    .await?;
    Ok(())
}

pub async fn get_project(db: &Conn, name: &str) -> Result<Option<Project>, DbError> {
    let name = checked_name(name)?;
    let row: Option<ProjectRow> = db.sql(format!("SELECT {PROJECT_COLUMNS} FROM projects WHERE reference_name = :name LIMIT 1")).bind("name", &name).one().await?;
    Ok(row.map(Project::from))
}

/// Writes every field of `project` over the project now called `original_name` (a field left
/// empty is cleared). `false` when no project has that name any more. When `start_date` moves,
/// any pinned «no antes de» dates on `project_task` shift by the same delta so the whole
/// schedule moves with the project start.
pub async fn update_project_named(db: &Conn, original_name: &str, project: Project) -> Result<bool, DbError> {
    let original = checked_name(original_name)?;
    let record = checked_record(project)?;
    let new_start = record.start_date.as_deref().and_then(metra_calc::calendario::Date::parse);
    db.tx(async |conn| {
        let before: Option<(RecordId, Option<String>)> = conn
            .sql("SELECT id, start_date FROM projects WHERE reference_name = :original LIMIT 1")
            .bind("original", &original)
            .one()
            .await?;
        let Some((id, old_start)) = before else {
            return Ok(false);
        };
        conn.sql(
            "UPDATE projects SET reference_name = :name, project_name = :project_name, folded = :folded, client = :client, district = :district, province = :province, \
             department = :department, address = :address, elaboration_date = :elaboration_date, \
             start_date = :start_date, end_date = :end_date, status = :status, term_days = :term_days WHERE id = :id",
        )
        .bind("id", &id)
        .bind_struct(&record)
        .run()
        .await?;
        if original != record.name {
            let members: Vec<(RecordId, String, String)> = conn
                .sql("SELECT id, sees, edits FROM bix_member WHERE instr(sees, :orig) > 0 OR instr(edits, :orig) > 0")
                .bind("orig", &original)
                .all()
                .await?;
            for (member, sees, edits) in members {
                let next_sees = renamed(&sees, &original, &record.name);
                let next_edits = renamed(&edits, &original, &record.name);
                if next_sees.is_some() || next_edits.is_some() {
                    conn.sql("UPDATE bix_member SET sees = :sees, edits = :edits WHERE id = :id")
                        .bind("id", &member)
                        .bind("sees", next_sees.as_deref().unwrap_or(&sees))
                        .bind("edits", next_edits.as_deref().unwrap_or(&edits))
                        .run()
                        .await?;
                }
            }
        }
        if let (Some(previous), Some(new_start)) = (old_start.as_deref().and_then(metra_calc::calendario::Date::parse), new_start) {
            let delta = new_start.days() - previous.days();
            if delta != 0 {
                let pinned: Vec<(RecordId, String)> = conn
                    .sql("SELECT id, start FROM project_task WHERE project = :project AND start IS NOT NULL")
                    .bind("project", &id)
                    .all()
                    .await?;
                #[derive(Serialize)]
                struct Shift<'a> {
                    id: &'a RecordId,
                    start: String,
                }
                let updates: Vec<Shift<'_>> = pinned
                    .iter()
                    .filter_map(|(task, start)| {
                        metra_calc::calendario::Date::parse(start).map(|date| Shift { id: task, start: date.add_days(delta).to_string() })
                    })
                    .collect();
                if !updates.is_empty() {
                    conn.sql(
                        "UPDATE project_task \
                         SET start = (SELECT json_extract(value, '$.start') FROM json_each(:updates) WHERE json_extract(value, '$.id') = project_task.id) \
                         WHERE project = :project AND id IN (SELECT json_extract(value, '$.id') FROM json_each(:updates))",
                    )
                    .bind("project", &id)
                    .bind_json("updates", &updates)
                    .run()
                    .await?;
                }
            }
        }
        Ok(true)
    })
    .await
}

pub async fn delete_project(db: &Conn, name: &str) -> Result<bool, DbError> {
    let name = checked_name(name)?;
    Ok(!delete_projects_batch(db, &[name]).await?.is_empty())
}

/// Atomically deletes all listed `names` and their child rows in a single transaction.
pub async fn delete_projects_batch(db: &Conn, names: &[String]) -> Result<Vec<String>, DbError> {
    let mut checked = Vec::with_capacity(names.len());
    for name in names {
        checked.push(checked_name(name)?);
    }
    if checked.is_empty() {
        return Ok(Vec::new());
    }
    db.tx(async |conn| {
        let found: Vec<(RecordId, String)> = conn
            .sql("SELECT id, reference_name FROM projects WHERE reference_name IN (SELECT value FROM json_each(:names))")
            .bind_json("names", &checked)
            .all()
            .await?;
        if found.is_empty() {
            return Ok(Vec::new());
        }
        let ids: Vec<RecordId> = found.iter().map(|(id, _)| id.clone()).collect();
        let deleted_names: Vec<String> = found.into_iter().map(|(_, name)| name).collect();
        for table in ["project_sub", "project_acu", "project_item", "project_input", "project_overhead", "project_footer", "project_monomial", "project_task", "ai_message"] {
            conn.sql(format!("DELETE FROM {table} WHERE project IN (SELECT value FROM json_each(:ids))"))
                .bind_json("ids", &ids)
                .run()
                .await?;
        }
        conn.sql("DELETE FROM projects WHERE id IN (SELECT value FROM json_each(:ids))")
            .bind_json("ids", &ids)
            .run()
            .await?;
        let deleted_set: std::collections::HashSet<&str> = deleted_names.iter().map(String::as_str).collect();
        let members: Vec<(RecordId, String, String)> = conn.sql("SELECT id, sees, edits FROM bix_member").all().await?;
        for (member, sees, edits) in members {
            let filter_json = |raw: &str| -> Option<String> {
                let mut list: Vec<String> = serde_json::from_str(raw).ok()?;
                let before = list.len();
                list.retain(|n| !deleted_set.contains(n.as_str()));
                (list.len() != before).then(|| serde_json::to_string(&list).unwrap_or_else(|_| raw.to_owned()))
            };
            let next_sees = filter_json(&sees);
            let next_edits = filter_json(&edits);
            if next_sees.is_some() || next_edits.is_some() {
                conn.sql("UPDATE bix_member SET sees = :sees, edits = :edits WHERE id = :id")
                    .bind("id", &member)
                    .bind("sees", next_sees.as_deref().unwrap_or(&sees))
                    .bind("edits", next_edits.as_deref().unwrap_or(&edits))
                    .run()
                    .await?;
            }
        }
        Ok(deleted_names)
    })
    .await
}

/// Atomically clones `source_name` (budget, ACU, takeoffs, specs, overheads, footer, formula
/// and schedule) into a new project called `new_name`. Returns `false` if `source_name` is gone.
pub async fn duplicate_project(db: &Conn, source_name: &str, new_name: &str) -> Result<bool, DbError> {
    let source = checked_name(source_name)?;
    let new_name = checked_name(new_name)?;
    let prefix = Uuid::new_v4().to_string();
    let new_id = RecordId::new("projects", Uuid::new_v4());
    db.tx(async |conn| {
        let found: Option<(RecordId, String, Option<String>, Option<String>)> = conn
            .sql("SELECT id, schedule_resources, project_name, client FROM projects WHERE reference_name = :source LIMIT 1")
            .bind("source", &source)
            .one()
            .await?;
        let Some((source_id, resources, project_name, client)) = found else {
            return Ok(false);
        };
        let resources = clone_json_ids(&resources, "input", &prefix);
        let new_folded = project_folded(&new_name, project_name.as_deref(), client.as_deref());
        let copied = conn
            .sql(
                "INSERT INTO projects (id, reference_name, project_name, folded, client, district, province, department, address, elaboration_date, start_date, end_date, status, term_days, budget_total, \
                 formula_area, formula_month, schedule_week, schedule_holidays, schedule_workers, schedule_machines, schedule_crews, schedule_least, schedule_resources) \
                 SELECT :new_id, :new_name, project_name, :new_folded, client, district, province, department, address, elaboration_date, start_date, end_date, status, term_days, budget_total, \
                 formula_area, formula_month, schedule_week, schedule_holidays, schedule_workers, schedule_machines, schedule_crews, schedule_least, :resources \
                 FROM projects WHERE id = :source",
            )
            .bind("new_id", &new_id)
            .bind("new_name", &new_name)
            .bind("new_folded", &new_folded)
            .bind("resources", &resources)
            .bind("source", &source_id)
            .run()
            .await?;
        if copied == 0 {
            return Ok(false);
        }
        // Every source read uses its indexed project column, and the ids are rewritten as text.
        let key = "substr(id, instr(id, ':') + 1)";
        let child = |table: &str| format!("'{table}:' || :prefix || '_' || {key}");
        let link = |table: &str, column: &str| format!("'{table}:' || :prefix || '_' || substr({column}, instr({column}, ':') + 1)");
        let statements = [
            format!(
                "INSERT INTO project_input (id, project, input, price) \
                 SELECT {}, :new_id, input, price FROM project_input WHERE project = :source",
                child("project_input")
            ),
            format!(
                "INSERT INTO project_item (id, project, item, key, productivity, total_quantity, quantities, steel, kind, code, parent, unit, specs, hours_per_day, catalog) \
                 SELECT {}, :new_id, item, key, productivity, total_quantity, quantities, steel, kind, code, \
                 CASE WHEN parent IS NULL THEN NULL ELSE {} END, unit, specs, hours_per_day, catalog \
                 FROM project_item WHERE project = :source",
                child("project_item"),
                link("project_item", "parent")
            ),
            format!(
                "INSERT INTO project_acu (id, src, dst, project, crew_size, quantity, waste) \
                 SELECT {}, {}, {}, :new_id, crew_size, quantity, waste FROM project_acu WHERE project = :source",
                child("project_acu"),
                link("project_item", "src"),
                link("project_input", "dst")
            ),
            format!(
                "INSERT INTO project_sub (id, src, dst, project, quantity, waste) \
                 SELECT {}, {}, {}, :new_id, quantity, waste FROM project_sub WHERE project = :source",
                child("project_sub"),
                link("project_item", "src"),
                link("project_item", "dst")
            ),
            format!(
                "INSERT INTO project_overhead (id, project, section, position, kind, name, unit, quantity, months, share, price) \
                 SELECT {}, :new_id, section, position, kind, name, unit, quantity, months, share, price FROM project_overhead WHERE project = :source",
                child("project_overhead")
            ),
            format!(
                "INSERT INTO project_footer (id, project, position, alias, name, method, value, formula, highlight, iu) \
                 SELECT {}, :new_id, position, alias, name, method, value, formula, highlight, iu FROM project_footer WHERE project = :source",
                child("project_footer")
            ),
            format!(
                "INSERT INTO project_monomial (id, project, position, symbol, codes) \
                 SELECT {}, :new_id, position, symbol, codes FROM project_monomial WHERE project = :source",
                child("project_monomial")
            ),
        ];
        for statement in statements {
            conn.sql(statement.as_str()).bind("prefix", &prefix).bind("new_id", &new_id).bind("source", &source_id).run().await?;
        }
        // The schedule's rows name partidas (and their links do too), so their JSON is rewritten
        // per row instead of by a plain copy.
        #[derive(Deserialize)]
        struct Task {
            id: RecordId,
            item: RecordId,
            days: Option<i64>,
            crews: Option<f64>,
            links: String,
            start: Option<String>,
            progress: Option<f64>,
        }
        let tasks: Vec<Task> = conn
            .sql("SELECT id, item, days, crews, links, start, progress FROM project_task WHERE project = :source")
            .bind("source", &source_id)
            .all()
            .await?;
        if !tasks.is_empty() {
            #[derive(Serialize)]
            struct ClonedTask {
                id: RecordId,
                item: RecordId,
                days: Option<i64>,
                crews: Option<f64>,
                links: String,
                start: Option<String>,
                progress: Option<f64>,
            }
            let cloned: Vec<ClonedTask> = tasks
                .into_iter()
                .map(|task| ClonedTask {
                    id: clone_id("project_task", &prefix, &task.id),
                    item: clone_id("project_item", &prefix, &task.item),
                    days: task.days,
                    crews: task.crews,
                    links: clone_json_ids(&task.links, "from", &prefix),
                    start: task.start,
                    progress: task.progress,
                })
                .collect();
            conn.sql(
                "INSERT INTO project_task (id, project, item, days, crews, links, start, progress) \
                 SELECT json_extract(value, '$.id'), :project, json_extract(value, '$.item'), \
                        json_extract(value, '$.days'), json_extract(value, '$.crews'), \
                        json_extract(value, '$.links'), json_extract(value, '$.start'), \
                        json_extract(value, '$.progress') \
                 FROM json_each(:tasks)",
            )
            .bind("project", &new_id)
            .bind_json("tasks", &cloned)
            .run()
            .await?;
        }
        Ok(true)
    })
    .await
}

pub const PROJECT_PAGE_SIZE: usize = 30;

pub async fn list_projects_page(db: &Conn, after: Option<&str>, search: &str) -> Result<(Vec<Project>, bool, usize), DbError> {
    list_projects_page_for(db, after, search, None).await
}

pub(crate) async fn list_projects_page_for(db: &Conn, after: Option<&str>, search: &str, allowed: Option<&[String]>) -> Result<(Vec<Project>, bool, usize), DbError> {
    let after = after.unwrap_or_default();
    let search = metra_comun::texto::fold(search);
    let (rows, total): (Vec<ProjectRow>, i64) = match (allowed, after.is_empty(), search.is_empty()) {
        (Some(allowed), true, true) => {
            let rows = db
                .sql(format!("SELECT {PROJECT_COLUMNS} FROM projects WHERE reference_name IN (SELECT value FROM json_each(:allowed)) ORDER BY reference_name ASC LIMIT :limit"))
                .bind_json("allowed", allowed)
                .bind("limit", (PROJECT_PAGE_SIZE + 1) as i64)
                .all()
                .await?;
            let total = db.sql("SELECT count(*) FROM projects WHERE reference_name IN (SELECT value FROM json_each(:allowed))").bind_json("allowed", allowed).one().await?.unwrap_or(0);
            (rows, total)
        }
        (Some(allowed), false, true) => {
            let rows = db
                .sql(format!("SELECT {PROJECT_COLUMNS} FROM projects WHERE reference_name IN (SELECT value FROM json_each(:allowed)) AND reference_name > :after ORDER BY reference_name ASC LIMIT :limit"))
                .bind_json("allowed", allowed)
                .bind("after", after)
                .bind("limit", (PROJECT_PAGE_SIZE + 1) as i64)
                .all()
                .await?;
            let total = db.sql("SELECT count(*) FROM projects WHERE reference_name IN (SELECT value FROM json_each(:allowed))").bind_json("allowed", allowed).one().await?.unwrap_or(0);
            (rows, total)
        }
        (Some(allowed), _, false) => {
            let sql_rows = if after.is_empty() {
                format!(
                    "SELECT {PROJECT_COLUMNS} FROM projects WHERE reference_name IN (SELECT value FROM json_each(:allowed)) \
                     AND instr(folded, :search) > 0 \
                     ORDER BY reference_name ASC LIMIT :limit"
                )
            } else {
                format!(
                    "SELECT {PROJECT_COLUMNS} FROM projects WHERE reference_name IN (SELECT value FROM json_each(:allowed)) AND reference_name > :after \
                     AND instr(folded, :search) > 0 \
                     ORDER BY reference_name ASC LIMIT :limit"
                )
            };
            let rows = db.sql(sql_rows).bind_json("allowed", allowed).bind("after", after).bind("search", &search).bind("limit", (PROJECT_PAGE_SIZE + 1) as i64).all().await?;
            let total = db
                .sql(
                    "SELECT count(*) FROM projects WHERE reference_name IN (SELECT value FROM json_each(:allowed)) \
                     AND instr(folded, :search) > 0",
                )
                .bind_json("allowed", allowed)
                .bind("search", &search)
                .one()
                .await?
                .unwrap_or(0);
            (rows, total)
        }
        (None, true, true) => {
            let rows = db.sql(format!("SELECT {PROJECT_COLUMNS} FROM projects ORDER BY reference_name ASC LIMIT :limit")).bind("limit", (PROJECT_PAGE_SIZE + 1) as i64).all().await?;
            let total = db.sql("SELECT count(*) FROM projects").one().await?.unwrap_or(0);
            (rows, total)
        }
        (None, false, true) => {
            let rows = db
                .sql(format!("SELECT {PROJECT_COLUMNS} FROM projects WHERE reference_name > :after ORDER BY reference_name ASC LIMIT :limit"))
                .bind("after", after)
                .bind("limit", (PROJECT_PAGE_SIZE + 1) as i64)
                .all()
                .await?;
            let total = db.sql("SELECT count(*) FROM projects").one().await?.unwrap_or(0);
            (rows, total)
        }
        (None, _, false) => {
            let sql_rows = if after.is_empty() {
                format!(
                    "SELECT {PROJECT_COLUMNS} FROM projects \
                     WHERE instr(folded, :search) > 0 \
                     ORDER BY reference_name ASC LIMIT :limit"
                )
            } else {
                format!(
                    "SELECT {PROJECT_COLUMNS} FROM projects WHERE reference_name > :after \
                     AND instr(folded, :search) > 0 \
                     ORDER BY reference_name ASC LIMIT :limit"
                )
            };
            let rows = db.sql(sql_rows).bind("after", after).bind("search", &search).bind("limit", (PROJECT_PAGE_SIZE + 1) as i64).all().await?;
            let total = db
                .sql("SELECT count(*) FROM projects WHERE instr(folded, :search) > 0")
                .bind("search", &search)
                .one()
                .await?
                .unwrap_or(0);
            (rows, total)
        }
    };
    let has_more = rows.len() > PROJECT_PAGE_SIZE;
    Ok((rows.into_iter().take(PROJECT_PAGE_SIZE).map(Project::from).collect(), has_more, total as usize))
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn database(name: &str) -> Conn {
        let path = metra_comun::test_path(name);
        let (_database, conn) = Conn::open_file(path.to_str().unwrap()).await.unwrap();
        metra_comun::schema::initialize(&conn).await.unwrap();
        conn
    }

    #[tokio::test]
    async fn projects_are_created_listed_renamed_and_deleted() {
        let conn = database("projects").await;
        let mut project = Project::new("  Obra Uno  ").unwrap();
        project.client = Some("Municipalidad".into());
        create_project(&conn, project).await.unwrap();
        let read = get_project(&conn, "Obra Uno").await.unwrap().unwrap();
        assert_eq!(read.client.as_deref(), Some("Municipalidad"));
        create_project(&conn, Project::new("Obra Dos").unwrap()).await.unwrap();
        let (page, more, total) = list_projects_page(&conn, None, "").await.unwrap();
        assert_eq!(page.iter().map(|project| project.name.as_str()).collect::<Vec<_>>(), ["Obra Dos", "Obra Uno"]);
        assert!(!more && total == 2);
        let (found, _, total) = list_projects_page(&conn, None, "municipal").await.unwrap();
        assert_eq!((found.len(), total), (1, 1));
        // Renaming keeps the mirror of the budget's total.
        conn.sql("UPDATE projects SET budget_total = 12.5 WHERE reference_name = 'Obra Uno'").run().await.unwrap();
        let renamed = Project { name: "Obra Primera".into(), ..read };
        assert!(update_project_named(&conn, "Obra Uno", renamed).await.unwrap());
        assert_eq!(get_project(&conn, "Obra Primera").await.unwrap().unwrap().budget_total, Some(12.5));
        assert!(!update_project_named(&conn, "Obra Uno", Project::new("Otra").unwrap()).await.unwrap());
        assert!(delete_project(&conn, "Obra Primera").await.unwrap());
        assert!(!delete_project(&conn, "Obra Primera").await.unwrap());
        assert_eq!(list_projects_page(&conn, None, "").await.unwrap().2, 1);
    }

    #[tokio::test]
    async fn a_duplicate_copies_the_project_and_its_parts_under_new_ids() {
        let conn = database("projects_duplicate").await;
        let source = Project::new("Original").unwrap();
        create_project(&conn, source).await.unwrap();
        let source_id: RecordId = conn.sql("SELECT id FROM projects WHERE reference_name = 'Original'").one().await.unwrap().unwrap();
        conn.sql("INSERT INTO project_input (id, project, input, price) VALUES ('project_input:cemento', :project, 'input:cemento', 25.0)")
            .bind("project", &source_id)
            .run()
            .await
            .unwrap();
        conn.sql(
            "INSERT INTO project_item (id, project, item, key, kind, code, total_quantity) \
             VALUES ('project_item:01', :project, 'Obras preliminares', 'obras preliminares', 'title', '01', 0)",
        )
        .bind("project", &source_id)
        .run()
        .await
        .unwrap();
        conn.sql(
            "INSERT INTO project_task (id, project, item, days, links) \
             VALUES ('project_task:01', :project, 'project_item:01', 5, '[{\"from\":\"project_item:01\",\"kind\":\"fs\",\"lag\":0}]')",
        )
        .bind("project", &source_id)
        .run()
        .await
        .unwrap();
        assert!(duplicate_project(&conn, "Original", "Copia").await.unwrap());
        let copy: RecordId = conn.sql("SELECT id FROM projects WHERE reference_name = 'Copia'").one().await.unwrap().unwrap();
        assert_ne!(copy, source_id);
        let items: Vec<RecordId> = conn.sql("SELECT id FROM project_item WHERE project = :project").bind("project", &copy).all().await.unwrap();
        assert_eq!(items.len(), 1);
        assert_ne!(items[0].text(), "project_item:01", "the clone has its own id");
        let links: String = conn.sql("SELECT links FROM project_task WHERE project = :project").bind("project", &copy).one().await.unwrap().unwrap();
        assert!(links.contains(&items[0].text()), "the cloned link points at the cloned partida: {links}");
        assert!(!duplicate_project(&conn, "No existe", "Otra").await.unwrap());
    }
}
