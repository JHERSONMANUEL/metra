//! Where the schedule's data lives, read and written apart from the budget (its load never
//! reads it): the calendar on the project (`projects.schedule_week`, `schedule_holidays`), the
//! start of the works (`projects.start_date`, from the project's data) and one `project_task`
//! row per partida with something set. Each write reads the data back in the same request.

use metra_comun::RecordId;
use surrealdb::types::SurrealValue;

use super::calendario::{Calendar, DEFAULT_WEEK, Date};
use super::dependencias::{Link, LinkKind};
use super::modelo::ScheduleData;
use super::plazo::{MAX_TERM_DAYS, term_days};
use super::recursos::{Limits, ResourceLimit};
use super::tareas::TaskSettings;
use metra_comun::rule::{Rule, Thing};
use metra_comun::{DbError, DomainError, error::checked};
use metra_presupuesto::{Amount, BudgetRepository};

/// The schedule's data of `$project`: 2 statements.
const READ: &str =
    "SELECT start_date, end_date, term_days, schedule_week, schedule_holidays, schedule_workers, schedule_machines, schedule_crews, schedule_least, schedule_resources FROM ONLY $project;
SELECT item, days, crews, links, start, progress FROM project_task WHERE project = $project;";
const READ_STATEMENTS: usize = 2;

#[derive(SurrealValue)]
struct StoredProject {
    start_date: Option<String>,
    end_date: Option<String>,
    term_days: Option<i64>,
    schedule_week: Option<i64>,
    schedule_holidays: Option<Vec<String>>,
    schedule_workers: Option<f64>,
    schedule_machines: Option<f64>,
    schedule_crews: Option<i64>,
    schedule_least: Option<f64>,
    schedule_resources: Option<Vec<StoredResourceLimit>>,
}

#[derive(SurrealValue)]
struct StoredResourceLimit {
    input: RecordId,
    most: Option<f64>,
    least: Option<f64>,
}

#[derive(SurrealValue)]
struct StoredLink {
    from: RecordId,
    kind: String,
    lag: i64,
    /// Only stored when the desfase is in calendar days.
    calendar: Option<bool>,
}

#[derive(SurrealValue)]
struct StoredTask {
    item: RecordId,
    days: Option<i64>,
    crews: Option<f64>,
    links: Vec<StoredLink>,
    start: Option<String>,
    progress: Option<Amount>,
}

/// What the schedule stores beside the budget, on the budget's own repository (the schedule is
/// its own crate): `use metra_cronograma::ScheduleStore` and call them as methods. Static
/// dispatch, nothing boxed.
pub trait ScheduleStore {
    /// The schedule's data: the start, the calendar and what was set for each partida.
    fn schedule_data(&self) -> impl Future<Output = Result<ScheduleData, DbError>> + Send;

    /// Saves what was set for one partida (nothing set: its row goes) and reads the data back.
    /// The links' cycle is checked before (`check_task`), with the budget on screen.
    fn save_task(&self, item: &RecordId, settings: &TaskSettings) -> impl Future<Output = Result<ScheduleData, DbError>> + Send;

    /// Saves what was set for several partidas at once (an assistant's proposal), in one
    /// transaction, and reads the data back. Each one is checked as `save_task` checks it.
    fn save_tasks(&self, tasks: &[(RecordId, TaskSettings)]) -> impl Future<Output = Result<ScheduleData, DbError>> + Send;

    /// Makes the project's plazo the schedule's: its end `end` and the calendar days from its
    /// start to it (the project's table shows them), and reads the data back.
    fn save_term(&self, start: Date, end: Date) -> impl Future<Output = Result<ScheduleData, DbError>> + Send;

    /// Updates the project's dates and plazo (`start_date`, `end_date`, `term_days`) directly
    /// from the schedule and reads the schedule's data back.
    fn save_project_dates(&self, start: Option<Date>, end: Option<Date>, term: Option<u32>) -> impl Future<Output = Result<ScheduleData, DbError>> + Send;

    /// Saves the daily limits (what is out of range: none) and reads the data back.
    fn save_limits(&self, limits: Limits) -> impl Future<Output = Result<ScheduleData, DbError>> + Send;

    /// Saves the limits of single inputs (what is out of range, or a second one of an input,
    /// is left out) and reads the data back.
    fn save_resource_limits(&self, limits: &[ResourceLimit]) -> impl Future<Output = Result<ScheduleData, DbError>> + Send;

    /// Saves the working days of the week and the holidays, and reads the data back.
    fn save_calendar(&self, calendar: &Calendar) -> impl Future<Output = Result<ScheduleData, DbError>> + Send;

    /// The whole schedule of a project just imported (a `.metra`), in one transaction: the
    /// calendar, the daily limits and every partida's row. What does not pass
    /// `TaskSettings::check` is left out.
    fn import_schedule(&self, calendar: &Calendar, limits: Limits, tasks: &[(RecordId, TaskSettings)]) -> impl Future<Output = Result<(), DbError>> + Send;
}

impl ScheduleStore for BudgetRepository {
    async fn schedule_data(&self) -> Result<ScheduleData, DbError> {
        let response = self.connection().query(READ).bind(("project", self.project_id().clone())).await?;
        schedule_data(checked(response)?)
    }

    async fn save_task(&self, item: &RecordId, settings: &TaskSettings) -> Result<ScheduleData, DbError> {
        settings.check()?;
        let stored = stored(item, settings);
        let query = schedule_write(self, include_str!("queries/save_task.surql"))?.bind(("item", item.clone())).bind(("task", stored));
        schedule_data(checked(query.query(READ).await?)?)
    }

    async fn save_tasks(&self, tasks: &[(RecordId, TaskSettings)]) -> Result<ScheduleData, DbError> {
        for (_, settings) in tasks {
            settings.check()?;
        }
        let items: Vec<RecordId> = tasks.iter().map(|(item, _)| item.clone()).collect();
        let rows: Vec<StoredTask> = tasks.iter().filter_map(|(item, settings)| stored(item, settings)).collect();
        let query = schedule_write(self, include_str!("queries/save_tasks.surql"))?.bind(("items", items)).bind(("tasks", rows));
        schedule_data(checked(query.query(READ).await?)?)
    }

    async fn save_term(&self, start: Date, end: Date) -> Result<ScheduleData, DbError> {
        let days = term_days(start, end).filter(|days| *days <= MAX_TERM_DAYS).ok_or(DomainError::TermDays { max: MAX_TERM_DAYS })?;
        let query = schedule_write(self, "UPDATE $project SET end_date = $end, term_days = $days;")?.bind(("end", end.to_string())).bind(("days", i64::from(days)));
        schedule_data(checked(query.query(READ).await?)?)
    }

    async fn save_project_dates(&self, start: Option<Date>, end: Option<Date>, term: Option<u32>) -> Result<ScheduleData, DbError> {
        if term.is_some_and(|days| days == 0 || days > MAX_TERM_DAYS) {
            return Err(DomainError::TermDays { max: MAX_TERM_DAYS }.into());
        }
        if let (Some(start), Some(end)) = (start, end)
            && end < start
        {
            return Err(DomainError::DateOrder.into());
        }
        let query = schedule_write(self, "UPDATE $project SET start_date = $start, end_date = $end, term_days = $days;")?
            .bind(("start", start.map(|date| date.to_string())))
            .bind(("end", end.map(|date| date.to_string())))
            .bind(("days", term.map(i64::from)));
        schedule_data(checked(query.query(READ).await?)?)
    }

    async fn save_limits(&self, limits: Limits) -> Result<ScheduleData, DbError> {
        let limits = limits.checked();
        let query = schedule_write(self, "UPDATE $project SET schedule_workers = $workers, schedule_machines = $machines, schedule_crews = $crews, schedule_least = $least;")?
            .bind(("workers", limits.workers))
            .bind(("machines", limits.machines))
            .bind(("crews", limits.crews.map(i64::from)))
            .bind(("least", limits.least));
        schedule_data(checked(query.query(READ).await?)?)
    }

    async fn save_resource_limits(&self, limits: &[ResourceLimit]) -> Result<ScheduleData, DbError> {
        let rows = stored_limits(limits);
        let query = schedule_write(self, "UPDATE $project SET schedule_resources = $rows;")?.bind(("rows", rows));
        schedule_data(checked(query.query(READ).await?)?)
    }

    async fn save_calendar(&self, calendar: &Calendar) -> Result<ScheduleData, DbError> {
        let holidays: Vec<String> = calendar.holidays().iter().map(Date::to_string).collect();
        let query = schedule_write(self, "UPDATE $project SET schedule_week = $week, schedule_holidays = $holidays;")?.bind(("week", i64::from(calendar.week()))).bind(("holidays", holidays));
        schedule_data(checked(query.query(READ).await?)?)
    }

    async fn import_schedule(&self, calendar: &Calendar, limits: Limits, tasks: &[(RecordId, TaskSettings)]) -> Result<(), DbError> {
        let limits = limits.checked();
        let holidays: Vec<String> = calendar.holidays().iter().map(Date::to_string).collect();
        let rows: Vec<StoredTask> = tasks.iter().filter(|(_, settings)| settings.check().is_ok()).filter_map(|(item, settings)| stored(item, settings)).collect();
        let query = schedule_write(
            self,
            "UPDATE $project SET schedule_week = $week, schedule_holidays = $holidays, schedule_workers = $workers,
  schedule_machines = $machines, schedule_crews = $crews, schedule_least = $least;
DELETE project_task WHERE project = $project;
FOR $task IN $tasks {
  CREATE project_task SET project = $project, item = $task.item, days = $task.days, crews = $task.crews,
    links = $task.links, start = $task.start, progress = $task.progress;
};",
        )?
        .bind(("week", i64::from(calendar.week())))
        .bind(("holidays", holidays))
        .bind(("workers", limits.workers))
        .bind(("machines", limits.machines))
        .bind(("crews", limits.crews.map(i64::from)))
        .bind(("least", limits.least))
        .bind(("tasks", rows));
        checked(query.await?)?;
        Ok(())
    }
}

/// `body` in a transaction that checks the project still exists; refused to a reader.
fn schedule_write<'a>(repository: &'a BudgetRepository, body: &'static str) -> Result<surrealdb::method::Query<'a, surrealdb::engine::any::Any>, DbError> {
    if repository.is_read_only() {
        return Err(Rule::ReadOnly.into());
    }
    Ok(repository
        .connection()
        .query("BEGIN TRANSACTION; IF !record::exists($project) { THROW 'rule:gone:project'; };")
        .query(body)
        .query("COMMIT TRANSACTION;")
        .bind(("project", repository.project_id().clone())))
}

/// The row stored for a partida; none when nothing is set.
fn stored(item: &RecordId, settings: &TaskSettings) -> Option<StoredTask> {
    (!settings.is_empty()).then(|| StoredTask {
        item: item.clone(),
        days: settings.days.map(i64::from),
        crews: settings.crews.filter(|crews| *crews != 1.),
        links: settings.links.iter().map(|link| StoredLink { from: link.from.clone(), kind: link.kind.key().to_owned(), lag: i64::from(link.lag), calendar: link.calendar.then_some(true) }).collect(),
        start: settings.start.map(|date| date.to_string()),
        progress: (settings.progress != 0.).then_some(Amount::new(settings.progress)),
    })
}

/// The rows stored for the limits of single inputs: checked, one per input.
fn stored_limits(limits: &[ResourceLimit]) -> Vec<StoredResourceLimit> {
    let mut seen = rustc_hash::FxHashSet::default();
    limits
        .iter()
        .filter_map(|limit| limit.clone().checked())
        .filter(|limit| seen.insert(limit.input.clone()))
        .map(|limit| StoredResourceLimit { input: limit.input, most: limit.most, least: limit.least })
        .collect()
}

/// Reads the data from the last `READ_STATEMENTS` answers of a response. What another build or a
/// hand edit left unreadable (a wrong date, an unknown kind) is left out, never an error.
fn schedule_data(mut response: surrealdb::IndexedResults) -> Result<ScheduleData, DbError> {
    let start = response.num_statements() - READ_STATEMENTS;
    let project: Option<StoredProject> = response.take(start)?;
    let project = project.ok_or(Rule::Gone(Thing::Project))?;
    let tasks: Vec<StoredTask> = response.take(start + 1)?;
    let week = project.schedule_week.and_then(|week| u8::try_from(week).ok()).unwrap_or(DEFAULT_WEEK);
    let holidays = project.schedule_holidays.unwrap_or_default().iter().filter_map(|text| Date::parse(text)).collect();
    let calendar = Calendar::new(week, holidays).unwrap_or_default();
    let tasks = tasks
        .into_iter()
        .map(|task| {
            let links = task
                .links
                .into_iter()
                .filter_map(|link| {
                    let lag = i32::try_from(link.lag).ok()?;
                    Some(Link { from: link.from, kind: LinkKind::from_key(&link.kind)?, lag, calendar: lag != 0 && link.calendar == Some(true) })
                })
                .collect();
            let settings = TaskSettings {
                days: task.days.and_then(|days| u32::try_from(days).ok()),
                crews: task.crews.filter(|crews| crews.is_finite()),
                links,
                start: task.start.as_deref().and_then(Date::parse),
                progress: task.progress.map_or(0., Amount::get).clamp(0., 100.),
            };
            (task.item, settings)
        })
        .collect();
    let start = project.start_date.as_deref().and_then(Date::parse);
    let end = project.end_date.as_deref().and_then(Date::parse);
    let term = project.term_days.and_then(|days| u32::try_from(days).ok()).filter(|days| *days > 0).or_else(|| term_days(start?, end?));
    let limits =
        Limits { crews: project.schedule_crews.and_then(|crews| u32::try_from(crews).ok()), workers: project.schedule_workers, machines: project.schedule_machines, least: project.schedule_least }
            .checked();
    let resource_limits = project.schedule_resources.unwrap_or_default().into_iter().filter_map(|limit| ResourceLimit { input: limit.input, most: limit.most, least: limit.least }.checked()).collect();
    Ok(ScheduleData { start, end, term, calendar, limits, resource_limits, tasks })
}
