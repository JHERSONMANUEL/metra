//! Projects: create, read, rename, delete and list by pages. `Project` (domain) knows nothing of
//! the database; `ProjectRecord` is its row in `projects`, and the two conversions below are the
//! only place where the fields are listed.

use surrealdb::Surreal;
use surrealdb::engine::any::Any;
use surrealdb::types::SurrealValue;

use crate::comun::{DomainError, error::DbError, rule::Rule};
use crate::menu_proyecto::Project;

/// A row of `projects`, as written and read.
#[derive(SurrealValue)]
struct ProjectRecord {
    name: String,
    client: Option<String>,
    district: Option<String>,
    province: Option<String>,
    department: Option<String>,
    address: Option<String>,
    start_date: Option<String>,
    end_date: Option<String>,
    status: Option<String>,
    term_days: Option<u32>,
}

impl From<Project> for ProjectRecord {
    fn from(project: Project) -> Self {
        Self {
            name: project.name,
            client: project.client,
            district: project.district,
            province: project.province,
            department: project.department,
            address: project.address,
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
            client: row.client,
            district: row.district,
            province: row.province,
            department: row.department,
            address: row.address,
            start_date: row.start_date,
            end_date: row.end_date,
            status: row.status,
            term_days: row.term_days,
        }
    }
}

impl From<DomainError> for DbError {
    fn from(error: DomainError) -> Self {
        Rule::Project(error).into()
    }
}

/// A project name as stored: trimmed and within the length limit.
fn checked_name(name: &str) -> Result<String, DbError> {
    Ok(Project::new(name)?.name)
}

/// The row to write for `project`: validated, with its name trimmed.
fn checked_record(project: Project) -> Result<ProjectRecord, DbError> {
    project.validate()?;
    let name = checked_name(&project.name)?;
    Ok(ProjectRecord { name, ..project.into() })
}

pub async fn create_project(db: &Surreal<Any>, project: Project) -> Result<(), DbError> {
    let _: Option<ProjectRecord> = db.create("projects").content(checked_record(project)?).await?;
    Ok(())
}

pub async fn get_project(db: &Surreal<Any>, name: &str) -> Result<Option<Project>, DbError> {
    let name = checked_name(name)?;
    let mut response = db.query("SELECT * FROM projects WHERE name = $name LIMIT 1;").bind(("name", name)).await?;
    let rows: Vec<ProjectRecord> = response.take(0)?;
    Ok(rows.into_iter().next().map(Project::from))
}

/// Writes every field of `project` over the project now called `original_name` (a field left
/// empty is cleared). `false` when no project has that name any more.
pub async fn update_project_named(db: &Surreal<Any>, original_name: &str, project: Project) -> Result<bool, DbError> {
    let original = checked_name(original_name)?;
    let mut response = db.query("UPDATE projects MERGE $record WHERE name = $original;").bind(("record", checked_record(project)?)).bind(("original", original)).await?;
    let rows: Vec<ProjectRecord> = response.take(0)?;
    Ok(!rows.is_empty())
}

pub async fn delete_project(db: &Surreal<Any>, name: &str) -> Result<bool, DbError> {
    let name = checked_name(name)?;
    let mut response = db.query(include_str!("project/delete.surql")).bind(("name", name)).await?;
    response = response.check()?;
    // The deleted project is the answer just before COMMIT, however the script grows.
    let deleted = response.num_statements() - 2;
    let rows: Vec<ProjectRecord> = response.take(deleted)?;
    Ok(!rows.is_empty())
}

pub const PROJECT_PAGE_SIZE: usize = 30;

pub async fn list_projects_page(db: &Surreal<Any>, after: Option<&str>, search: &str) -> Result<(Vec<Project>, bool), DbError> {
    let mut response = db
        .query(include_str!("project/list_page.surql"))
        .bind(("after", after.unwrap_or_default().to_string()))
        .bind(("search", search.trim().to_lowercase()))
        .bind(("limit", PROJECT_PAGE_SIZE + 1))
        .await?;
    let mut records: Vec<ProjectRecord> = response.take(0)?;
    let has_more = records.len() > PROJECT_PAGE_SIZE;
    records.truncate(PROJECT_PAGE_SIZE);
    Ok((records.into_iter().map(Project::from).collect(), has_more))
}
