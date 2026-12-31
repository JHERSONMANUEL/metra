//! Export: a loaded budget and its project as a `ProjectFile`.

use std::path::Path;

use metra_comun::{RecordId, db::Conn};
use rustc_hash::FxHashMap as HashMap;

use metra_backup::metra_files::{
    AcuInfo, FooterInfo, FormulaInfo, InputInfo, ItemInfo, LinkInfo, MeasureInfo, OverheadInfo, ProjectFile, ProjectInfo, ScheduleInfo, SteelInfo, SubInfo, SubitemInfo, TaskInfo,
};

use metra_comun::DbError;
use metra_conexion::proyecto::{Project, get_project};
use metra_cronograma::{Calendar, Limits, ScheduleData, ScheduleStore};
use metra_presupuesto::{BudgetRepository, BudgetSnapshot, BudgetStore, Measurement};

/// The project as a file: its data, its budget as read, the fórmula's settings and the
/// cronograma, fetched concurrently in parallel.
pub async fn export_project(repository: &BudgetRepository, project: &Project) -> Result<ProjectFile, DbError> {
    let (snapshot, settings, schedule) = tokio::try_join!(repository.load(), repository.formula_settings(), repository.schedule_data())?;
    let mut file = export(project, &snapshot, settings.area, settings.month);
    file.schedule = schedule_info(&snapshot, &schedule);
    Ok(file)
}

/// Reads project `name` directly from an external Metra `.db`/`.sqlite` file (strictly read-only)
/// and returns its [`ProjectFile`].
pub async fn export_project_from_file(path: &Path, name: &str) -> Result<ProjectFile, DbError> {
    let (db, conn) = Conn::open_file_read_only(&path.to_string_lossy()).await?;
    let project = get_project(&conn, name).await?.ok_or(metra_comun::Rule::ProjectNotFound)?;
    let repo = BudgetRepository::open(conn, name).await?.read_only(true);
    let file = export_project(&repo, &project).await?;
    drop(repo);
    drop(db);
    Ok(file)
}

/// The file's bytes, refused as the `Rule` the user is shown.
pub fn encode(file: &ProjectFile) -> Result<Vec<u8>, DbError> {
    file.encode().map_err(super::said)
}

/// The file of a loaded budget. Names are looked up through ids once, here.
fn export(project: &Project, snapshot: &BudgetSnapshot, area: Option<i64>, month: Option<String>) -> ProjectFile {
    let mut owners: HashMap<&RecordId, (&str, bool)> = HashMap::with_capacity_and_hasher(snapshot.items.len() + snapshot.subitems.len(), Default::default());
    for item in snapshot.items.iter().filter(|item| !item.is_title()) {
        owners.insert(&item.id, (item.code.as_str(), false));
    }
    for item in &snapshot.subitems {
        owners.insert(&item.id, (item.item.as_str(), true));
    }
    let mut inputs_by_id: HashMap<&RecordId, &str> = HashMap::with_capacity_and_hasher(snapshot.inputs.len(), Default::default());
    for input in &snapshot.inputs {
        inputs_by_id.insert(&input.id, input.name.as_str());
    }
    let items = snapshot
        .items
        .iter()
        .map(|item| ItemInfo {
            code: item.code.clone(),
            name: item.item.clone(),
            unit: item.unit.clone(),
            title: item.is_title(),
            productivity: item.productivity.get(),
            hours: item.hours_per_day.get(),
            specs: item.specs.clone(),
            quantity: if item.quantities.is_empty() && item.steel.is_empty() { item.total_quantity.get() } else { 0. },
            quantities: item
                .quantities
                .iter()
                .map(|m: &Measurement| MeasureInfo {
                    description: m.description.clone(),
                    times: m.times.get(),
                    count: m.count.get(),
                    length: m.length.as_ref().map(|value| value.get()),
                    width: m.width.as_ref().map(|value| value.get()),
                    height: m.height.as_ref().map(|value| value.get()),
                    formula: m.formula.clone(),
                })
                .collect(),
            steel: item
                .steel
                .iter()
                .map(|row| SteelInfo {
                    description: row.description.clone(),
                    similar: row.similar.get(),
                    count: row.count.get(),
                    bar: row.bar.clone(),
                    weight: row.weight.get(),
                    length: row.length.get(),
                    hooks: row.hooks,
                    hook_count: row.hook_count.get(),
                    hook_length: row.hook_length.get(),
                    splices: row.splices,
                    splice_count: row.splice_count.get(),
                    splice_length: row.splice_length.get(),
                })
                .collect(),
        })
        .collect();
    let subitems = snapshot
        .subitems
        .iter()
        .map(|item| SubitemInfo { name: item.item.clone(), unit: item.unit.clone(), productivity: item.productivity.get(), hours: item.hours_per_day.get(), specs: item.specs.clone() })
        .collect();
    let inputs = snapshot
        .inputs
        .iter()
        .map(|input| InputInfo { name: input.name.clone(), unit: input.unit_name.clone(), kind: key_of(&input.type_id), price: input.price.get(), index: input.index.clone() })
        .collect();
    let acus = snapshot
        .acus
        .iter()
        .filter_map(|row| {
            let &(item, subitem) = owners.get(&row.item_id)?;
            let input = inputs_by_id.get(&row.input_id)?.to_string();
            Some(AcuInfo { item: item.to_owned(), subitem, input, quantity: row.quantity.get(), crew: row.crew_size.get(), waste: row.waste.get() })
        })
        .collect();
    let subs = snapshot
        .subs
        .iter()
        .filter_map(|row| {
            let &(item, subitem) = owners.get(&row.item_id)?;
            let &(sub, sub_is_subitem) = owners.get(&row.sub_id)?;
            Some(SubInfo { item: item.to_owned(), subitem, sub: sub.to_owned(), sub_is_subitem, quantity: row.quantity.get(), waste: row.waste.get() })
        })
        .collect();
    let overheads = snapshot
        .overhead
        .rows
        .iter()
        .map(|row| OverheadInfo {
            section: row.section.clone(),
            kind: row.kind.clone(),
            name: row.name.clone(),
            unit: row.unit.clone(),
            quantity: row.quantity.get(),
            months: row.months.as_ref().map(|value| value.get()),
            share: row.share.get(),
            price: row.price.get(),
        })
        .collect();
    let footer = snapshot
        .footer
        .iter()
        .map(|row| FooterInfo {
            alias: row.alias.clone(),
            name: row.name.clone(),
            method: row.method.clone(),
            value: row.value.get(),
            formula: row.formula.clone(),
            highlight: row.highlight,
            index: row.index.clone(),
        })
        .collect();
    ProjectFile {
        app: env!("CARGO_PKG_VERSION").to_owned(),
        project: ProjectInfo {
            name: project.name.clone(),
            project_name: project.project_name.clone(),
            client: project.client.clone(),
            district: project.district.clone(),
            province: project.province.clone(),
            department: project.department.clone(),
            address: project.address.clone(),
            elaboration_date: project.elaboration_date.clone(),
            start_date: project.start_date.clone(),
            end_date: project.end_date.clone(),
            status: project.status.clone(),
            term_days: project.term_days,
        },
        formula: (area.is_some() || month.is_some()).then_some(FormulaInfo { area, month }),
        inputs,
        items,
        subitems,
        acus,
        subs,
        overheads,
        footer,
        schedule: None,
    }
}

/// The cronograma as the file names it, by codes; none when nothing was set (the default
/// calendar and no partida's row), so such files stay as they were.
fn schedule_info(snapshot: &BudgetSnapshot, data: &ScheduleData) -> Option<ScheduleInfo> {
    if data.tasks.is_empty() && data.calendar == Calendar::default() && data.limits == Limits::default() {
        return None;
    }
    let codes: HashMap<&RecordId, &str> = snapshot.items.iter().map(|item| (&item.id, item.code.as_str())).collect();
    // In code order, so the same project writes the same file.
    let mut tasks: Vec<TaskInfo> = data
        .tasks
        .iter()
        .filter_map(|(id, settings)| {
            let links = settings
                .links
                .iter()
                .filter_map(|link| Some(LinkInfo { from: codes.get(&link.from)?.to_string(), kind: link.kind.key().to_owned(), lag: link.lag, calendar: link.calendar }))
                .collect();
            Some(TaskInfo { item: codes.get(id)?.to_string(), days: settings.days, crews: settings.crews, links, start: settings.start.map(|date| date.to_string()), progress: settings.progress })
        })
        .collect();
    tasks.sort_unstable_by(|a, b| a.item.cmp(&b.item));
    let limits = data.limits;
    Some(ScheduleInfo {
        week: data.calendar.week(),
        holidays: data.calendar.holidays().iter().map(|date| date.to_string()).collect(),
        tasks,
        workers_limit: limits.workers,
        machines_limit: limits.machines,
        crews_limit: limits.crews,
        workers_least: limits.least,
    })
}

/// The type a stored input's key names: the key of its `input_type` record.
pub(super) fn key_of(id: &RecordId) -> String {
    id.key_str().to_owned()
}
