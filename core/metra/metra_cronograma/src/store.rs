//! Where the schedule's data lives, read and written apart from the budget (its load never
//! reads it): the calendar on the project (`projects.schedule_week`, `schedule_holidays`), the
//! start of the works (`projects.start_date`, from the project's data) and one `project_task`
//! row per partida with something set. Each write reads the data back afterwards.

use rustc_hash::FxHashSet;
use serde::{Deserialize, Serialize};

use metra_comun::{RecordId, Uuid, db::Conn};
use metra_comun::rule::{Rule, Thing};

use super::calendario::{Calendar, DEFAULT_WEEK, Date};
use super::dependencias::{Link, LinkKind};
use super::modelo::ScheduleData;
use super::plazo::{MAX_TERM_DAYS, term_days};
use super::recursos::{Limits, ResourceLimit};
use super::tareas::TaskSettings;
use metra_comun::{DbError, DomainError};
use metra_datos::{Amount, BudgetRepository};

#[derive(Deserialize)]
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

#[derive(Deserialize, Serialize)]
struct StoredResourceLimit {
    input: RecordId,
    most: Option<f64>,
    least: Option<f64>,
}

#[derive(Deserialize, Serialize)]
struct StoredLink {
    from: RecordId,
    kind: String,
    lag: i64,
    /// Only stored when the desfase is in calendar days.
    calendar: Option<bool>,
}

#[derive(Deserialize)]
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
        let conn = self.scoped().await?;
        read(&conn, self.project_id()).await
    }

    async fn save_task(&self, item: &RecordId, settings: &TaskSettings) -> Result<ScheduleData, DbError> {
        settings.check()?;
        let task = stored(item, settings);
        let project = self.project_id().clone();
        write(self, async |conn| {
            ensure_items(conn, &project, task_ids(task.as_ref())).await?;
            conn.sql("DELETE FROM project_task WHERE project = :project AND item = :item").bind("project", &project).bind("item", item).run().await?;
            if let Some(task) = &task {
                insert_task(conn, &project, task).await?;
            }
            Ok(())
        })
        .await?;
        read_back(self).await
    }

    async fn save_tasks(&self, tasks: &[(RecordId, TaskSettings)]) -> Result<ScheduleData, DbError> {
        for (_, settings) in tasks {
            settings.check()?;
        }
        let items: Vec<RecordId> = tasks.iter().map(|(item, _)| item.clone()).collect();
        let rows: Vec<StoredTask> = tasks.iter().filter_map(|(item, settings)| stored(item, settings)).collect();
        let project = self.project_id().clone();
        write(self, async |conn| {
            ensure_items(conn, &project, items.iter().cloned().chain(rows.iter().flat_map(|task| task.links.iter().map(|link| link.from.clone()))).collect()).await?;
            conn.sql("DELETE FROM project_task WHERE project = :project AND item IN (SELECT value FROM json_each(:items))")
                .bind("project", &project)
                .bind_json("items", &items)
                .run()
                .await?;
            insert_tasks_batch(conn, &project, &rows).await?;
            Ok(())
        })
        .await?;
        read_back(self).await
    }

    async fn save_term(&self, start: Date, end: Date) -> Result<ScheduleData, DbError> {
        let days = term_days(start, end).filter(|days| *days <= MAX_TERM_DAYS).ok_or(DomainError::TermDays { max: MAX_TERM_DAYS })?;
        let project = self.project_id().clone();
        write(self, async |conn| {
            conn.sql("UPDATE projects SET end_date = :end, term_days = :days WHERE id = :project")
                .bind("project", &project)
                .bind("end", end.to_string())
                .bind("days", i64::from(days))
                .run()
                .await?;
            Ok(())
        })
        .await?;
        read_back(self).await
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
        let project = self.project_id().clone();
        write(self, async |conn| {
            if let Some(new_start) = start {
                let old_start: Option<Option<String>> = conn.sql("SELECT start_date FROM projects WHERE id = :project").bind("project", &project).one().await?;
                if let Some(delta) = old_start.flatten().as_deref().and_then(Date::parse).map(|old| new_start.days() - old.days()).filter(|&delta| delta != 0) {
                    let pinned: Vec<(RecordId, String)> = conn
                        .sql("SELECT id, start FROM project_task WHERE project = :project AND start IS NOT NULL")
                        .bind("project", &project)
                        .all()
                        .await?;
                    for (task, date) in pinned {
                        if let Some(date) = Date::parse(&date) {
                            conn.sql("UPDATE project_task SET start = :start WHERE id = :id").bind("id", &task).bind("start", date.add_days(delta).to_string()).run().await?;
                        }
                    }
                }
            }
            conn.sql("UPDATE projects SET start_date = :start, end_date = :end, term_days = :days WHERE id = :project")
                .bind("project", &project)
                .bind("start", start.map(|date| date.to_string()))
                .bind("end", end.map(|date| date.to_string()))
                .bind("days", term.map(i64::from))
                .run()
                .await?;
            Ok(())
        })
        .await?;
        read_back(self).await
    }

    async fn save_limits(&self, limits: Limits) -> Result<ScheduleData, DbError> {
        let limits = limits.checked();
        let project = self.project_id().clone();
        write(self, async |conn| {
            conn.sql("UPDATE projects SET schedule_workers = :workers, schedule_machines = :machines, schedule_crews = :crews, schedule_least = :least WHERE id = :project")
                .bind("project", &project)
                .bind("workers", limits.workers)
                .bind("machines", limits.machines)
                .bind("crews", limits.crews.map(i64::from))
                .bind("least", limits.least)
                .run()
                .await?;
            Ok(())
        })
        .await?;
        read_back(self).await
    }

    async fn save_resource_limits(&self, limits: &[ResourceLimit]) -> Result<ScheduleData, DbError> {
        let rows = stored_limits(limits);
        let project = self.project_id().clone();
        write(self, async |conn| {
            conn.sql("UPDATE projects SET schedule_resources = :rows WHERE id = :project").bind("project", &project).bind_json("rows", &rows).run().await?;
            Ok(())
        })
        .await?;
        read_back(self).await
    }

    async fn save_calendar(&self, calendar: &Calendar) -> Result<ScheduleData, DbError> {
        let holidays: Vec<String> = calendar.holidays().iter().map(Date::to_string).collect();
        let project = self.project_id().clone();
        write(self, async |conn| {
            conn.sql("UPDATE projects SET schedule_week = :week, schedule_holidays = :holidays WHERE id = :project")
                .bind("project", &project)
                .bind("week", i64::from(calendar.week()))
                .bind_json("holidays", &holidays)
                .run()
                .await?;
            Ok(())
        })
        .await?;
        read_back(self).await
    }

    async fn import_schedule(&self, calendar: &Calendar, limits: Limits, tasks: &[(RecordId, TaskSettings)]) -> Result<(), DbError> {
        let limits = limits.checked();
        let holidays: Vec<String> = calendar.holidays().iter().map(Date::to_string).collect();
        let rows: Vec<StoredTask> = tasks.iter().filter(|(_, settings)| settings.check().is_ok()).filter_map(|(item, settings)| stored(item, settings)).collect();
        let project = self.project_id().clone();
        write(self, async |conn| {
            conn.sql(
                "UPDATE projects SET schedule_week = :week, schedule_holidays = :holidays, schedule_workers = :workers, \
                 schedule_machines = :machines, schedule_crews = :crews, schedule_least = :least WHERE id = :project",
            )
            .bind("project", &project)
            .bind("week", i64::from(calendar.week()))
            .bind_json("holidays", &holidays)
            .bind("workers", limits.workers)
            .bind("machines", limits.machines)
            .bind("crews", limits.crews.map(i64::from))
            .bind("least", limits.least)
            .run()
            .await?;
            conn.sql("DELETE FROM project_task WHERE project = :project").bind("project", &project).run().await?;
            insert_tasks_batch(conn, &project, &rows).await?;
            Ok(())
        })
        .await
    }
}

/// `body` in a transaction that checks the project still exists; refused to a reader.
async fn write(repository: &BudgetRepository, body: impl AsyncFnOnce(&Conn) -> Result<(), DbError>) -> Result<(), DbError> {
    if repository.is_read_only() {
        return Err(Rule::ReadOnly.into());
    }
    repository.tx(body).await
}

/// The schedule's data read back after a write.
async fn read_back(repository: &BudgetRepository) -> Result<ScheduleData, DbError> {
    let conn = repository.scoped().await?;
    read(&conn, repository.project_id()).await
}

/// The rows a write names must be this project's partidas (`rule:item_other_project`).
async fn ensure_items(conn: &Conn, project: &RecordId, ids: Vec<RecordId>) -> Result<(), DbError> {
    if ids.is_empty() {
        return Ok(());
    }
    let unique: FxHashSet<RecordId> = ids.into_iter().collect();
    let rows: Vec<&RecordId> = unique.iter().collect();
    let found: Vec<RecordId> = conn
        .sql("SELECT id FROM project_item WHERE project = :project AND id IN (SELECT value FROM json_each(:ids))")
        .bind("project", project)
        .bind_json("ids", &rows)
        .all()
        .await?;
    if found.len() != unique.len() {
        return Err(Rule::ItemOtherProject.into());
    }
    Ok(())
}

/// The partida and every partida it waits for, as the write names them.
fn task_ids(task: Option<&StoredTask>) -> Vec<RecordId> {
    task.map(|task| std::iter::once(task.item.clone()).chain(task.links.iter().map(|link| link.from.clone())).collect()).unwrap_or_default()
}

/// Writes `rows` into `project_task` in 500-row JSON batches instead of N individual INSERTs.
async fn insert_tasks_batch(conn: &Conn, project: &RecordId, rows: &[StoredTask]) -> Result<(), DbError> {
    if rows.is_empty() {
        return Ok(());
    }
    #[derive(serde::Serialize)]
    struct Row<'a> {
        id: RecordId,
        item: &'a RecordId,
        days: Option<i64>,
        crews: Option<f64>,
        links: String,
        start: &'a Option<String>,
        progress: Option<f64>,
    }
    for chunk in rows.chunks(500) {
        let batch: Vec<Row<'_>> = chunk
            .iter()
            .map(|task| Row {
                id: RecordId::new("project_task", Uuid::new_v4()),
                item: &task.item,
                days: task.days,
                crews: task.crews,
                links: serde_json::to_string(&task.links).unwrap_or_else(|_| "[]".to_owned()),
                start: &task.start,
                progress: task.progress.map(Amount::get),
            })
            .collect();
        conn.sql(
            "INSERT INTO project_task (id, project, item, days, crews, links, start, progress) \
             SELECT json_extract(value, '$.id'), :project, json_extract(value, '$.item'), \
                    json_extract(value, '$.days'), json_extract(value, '$.crews'), \
                    json_extract(value, '$.links'), json_extract(value, '$.start'), \
                    json_extract(value, '$.progress') \
             FROM json_each(:rows)",
        )
        .bind("project", project)
        .bind_json("rows", &batch)
        .run()
        .await?;
    }
    Ok(())
}

/// Writes one `project_task` row.
async fn insert_task(conn: &Conn, project: &RecordId, task: &StoredTask) -> Result<(), DbError> {
    conn.sql(
        "INSERT INTO project_task (id, project, item, days, crews, links, start, progress) \
         VALUES (:id, :project, :item, :days, :crews, :links, :start, :progress)",
    )
    .bind("id", RecordId::new("project_task", Uuid::new_v4()))
    .bind("project", project)
    .bind("item", &task.item)
    .bind("days", task.days)
    .bind("crews", task.crews)
    .bind_json("links", &task.links)
    .bind("start", &task.start)
    .bind("progress", task.progress.map(Amount::get))
    .run()
    .await?;
    Ok(())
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

/// The schedule's data of a project. What another build or a hand edit left unreadable (a wrong
/// date, an unknown kind) is left out, never an error.
async fn read(conn: &Conn, id: &RecordId) -> Result<ScheduleData, DbError> {
    let stored: Option<StoredProject> = conn
        .sql(
            "SELECT start_date, end_date, term_days, schedule_week, schedule_holidays, schedule_workers, \
             schedule_machines, schedule_crews, schedule_least, schedule_resources \
             FROM projects WHERE id = :project LIMIT 1",
        )
        .bind("project", id)
        .one()
        .await?;
    let project = stored.ok_or(Rule::Gone(Thing::Project))?;
    let tasks: Vec<StoredTask> = conn
        .sql("SELECT item, days, crews, links, start, progress FROM project_task WHERE project = :project ORDER BY item")
        .bind("project", id)
        .all()
        .await?;
    Ok(build(project, tasks))
}

/// The schedule's data from the project's row and its tasks.
fn build(project: StoredProject, tasks: Vec<StoredTask>) -> ScheduleData {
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
    ScheduleData { start, end, term, calendar, limits, resource_limits, tasks }
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn setup(name: &str) -> (BudgetRepository, RecordId, RecordId, RecordId, RecordId) {
        let path = metra_comun::test_path(name);
        let (db, conn) = Conn::open_file(path.to_str().unwrap()).await.unwrap();
        std::mem::forget(db);
        metra_comun::schema::initialize_fresh(&conn).await.unwrap();

        let p1 = RecordId::new("projects", "p1");
        let p2 = RecordId::new("projects", "p2");
        conn.sql("INSERT INTO projects (id, reference_name) VALUES (:id, :name)").bind("id", &p1).bind("name", "Obra 1").run().await.unwrap();
        conn.sql("INSERT INTO projects (id, reference_name) VALUES (:id, :name)").bind("id", &p2).bind("name", "Obra 2").run().await.unwrap();

        let i1 = RecordId::new("project_item", "i1");
        let i2 = RecordId::new("project_item", "i2");
        let other_item = RecordId::new("project_item", "i3");
        for (id, project, code) in [(&i1, &p1, "01"), (&i2, &p1, "02"), (&other_item, &p2, "01")] {
            conn.sql("INSERT INTO project_item (id, project, item, key, kind, code) VALUES (:id, :p, 'Partida', 'partida', 'item', :c)")
                .bind("id", id)
                .bind("p", project)
                .bind("c", code)
                .run()
                .await
                .unwrap();
        }
        let inp = RecordId::new("project_input", "pi1");
        let repo = BudgetRepository::open(conn, "Obra 1").await.unwrap();
        (repo, i1, i2, other_item, inp)
    }

    #[tokio::test]
    async fn saves_and_reads_calendar_limits_tasks_dates_and_import() {
        let (repo, i1, i2, other_item, inp) = setup("schedule_store").await;

        let empty = repo.schedule_data().await.unwrap();
        assert!(empty.tasks.is_empty());
        assert_eq!(empty.calendar.week(), DEFAULT_WEEK);

        let holiday = Date::parse("2026-07-28").unwrap();
        let cal = Calendar::new(0b001_1111, vec![holiday]).unwrap();
        let data = repo.save_calendar(&cal).await.unwrap();
        assert_eq!(data.calendar.week(), 0b001_1111);
        assert_eq!(data.calendar.holidays(), &[holiday]);

        let limits = Limits { workers: Some(25.0), machines: Some(4.0), crews: Some(3), least: Some(2.0) };
        let data = repo.save_limits(limits).await.unwrap();
        assert_eq!(data.limits, limits);

        let rlimits = vec![
            ResourceLimit { input: inp.clone(), most: Some(10.0), least: Some(1.0) },
            ResourceLimit { input: inp.clone(), most: Some(5.0), least: None },
        ];
        let data = repo.save_resource_limits(&rlimits).await.unwrap();
        assert_eq!(data.resource_limits.len(), 1);
        assert_eq!(data.resource_limits[0].most, Some(10.0));

        let start1 = Date::parse("2026-03-02").unwrap();
        let s1 = TaskSettings { days: Some(5), crews: Some(2.0), links: vec![], start: Some(start1), progress: 25.0 };
        let s2 = TaskSettings {
            days: Some(3),
            crews: None,
            links: vec![Link { from: i1.clone(), kind: LinkKind::FinishStart, lag: 2, calendar: true }],
            start: None,
            progress: 0.0,
        };
        let data = repo.save_tasks(&[(i1.clone(), s1.clone()), (i2.clone(), s2.clone())]).await.unwrap();
        assert_eq!(data.tasks.len(), 2);
        assert_eq!(data.tasks[&i1].progress, 25.0);
        assert_eq!(data.tasks[&i2].links[0].from, i1);
        assert!(data.tasks[&i2].links[0].calendar);

        // Saving project dates shifts pinned task starts by the delta in start_date.
        let data = repo.save_project_dates(Some(Date::parse("2026-03-01").unwrap()), Some(Date::parse("2026-03-30").unwrap()), Some(30)).await.unwrap();
        assert_eq!(data.term, Some(30));
        let data = repo.save_project_dates(Some(Date::parse("2026-03-11").unwrap()), Some(Date::parse("2026-04-09").unwrap()), Some(30)).await.unwrap();
        assert_eq!(data.tasks[&i1].start, Some(Date::parse("2026-03-12").unwrap()));

        // Cross-project items and read-only repos are refused.
        assert!(matches!(repo.save_task(&other_item, &s1).await.unwrap_err(), DbError::Rule(Rule::ItemOtherProject)));
        assert!(matches!(repo.clone().read_only(true).save_task(&i1, &s1).await.unwrap_err(), DbError::Rule(Rule::ReadOnly)));

        // Empty settings delete the task row.
        let data = repo.save_task(&i2, &TaskSettings::default()).await.unwrap();
        assert_eq!(data.tasks.len(), 1);
        assert!(!data.tasks.contains_key(&i2));

        // save_term updates end_date and term_days.
        let data = repo.save_term(Date::parse("2026-03-11").unwrap(), Date::parse("2026-04-19").unwrap()).await.unwrap();
        assert_eq!(data.end, Date::parse("2026-04-19"));
        assert_eq!(data.term, Some(40));

        // import_schedule replaces calendar, limits and tasks in one transaction.
        repo.import_schedule(&Calendar::default(), Limits::default(), &[(i2.clone(), TaskSettings { days: Some(7), ..Default::default() })]).await.unwrap();
        let data = repo.schedule_data().await.unwrap();
        assert_eq!(data.tasks.len(), 1);
        assert_eq!(data.tasks[&i2].days, Some(7));
    }
}
