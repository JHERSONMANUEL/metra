//! Import: a `ProjectFile` written as a new project, all or nothing.

use crate::comun::RecordId;
use crate::cronograma::ScheduleStore;
use rustc_hash::FxHashMap as HashMap;
use surrealdb::{Surreal, engine::any::Any};

use metra_backup::metra_files::{MeasureInfo, ProjectFile, ProjectInfo, ScheduleInfo, SteelInfo};

use crate::{
    comun::{DbError, rule::Rule},
    cronograma::{Calendar, Date, Limits, Link, LinkKind, TaskSettings},
    presupuesto::{Amount, BudgetChange, BudgetRepository, FooterMethod, ImportMode, ItemKind, Measurement, OverheadKind, OverheadSection, SteelRow, reportes::sheet::SheetRow},
    proyecto::{Project, create_project, delete_project, get_project},
};

/// A file read from its bytes, refused as the `Rule` the user is shown.
pub fn decode(bytes: &[u8]) -> Result<ProjectFile, DbError> {
    ProjectFile::decode(bytes).map_err(super::said)
}

/// Writes `file` as a new project of `db`, under its name or the first free one after it, and
/// returns that name. A failure removes the project again.
pub async fn import_project(db: &Surreal<Any>, file: ProjectFile) -> Result<String, DbError> {
    let name = free_name(db, &file.project.name).await?;
    let project = project_of(&file.project, &name)?;
    create_project(db, project).await?;
    let written = async {
        let repository = BudgetRepository::open(db.clone(), &name).await?;
        write(&repository, &file).await
    }
    .await;
    match written {
        Ok(()) => Ok(name),
        Err(error) => {
            // The project came from this call, so removing it touches nothing else.
            let _ = delete_project(db, &name).await;
            Err(error)
        }
    }
}

async fn free_name(db: &Surreal<Any>, base: &str) -> Result<String, DbError> {
    let mut candidate = base.to_owned();
    let mut number = 1;
    loop {
        if get_project(db, &candidate).await?.is_none() {
            return Ok(candidate);
        }
        number += 1;
        candidate = format!("{base} ({number})");
    }
}

fn project_of(info: &ProjectInfo, name: &str) -> Result<Project, DbError> {
    let mut project = Project::new(name)?;
    project.client = info.client.clone();
    project.district = info.district.clone();
    project.province = info.province.clone();
    project.department = info.department.clone();
    project.address = info.address.clone();
    project.start_date = info.start_date.clone();
    project.end_date = info.end_date.clone();
    project.status = info.status.clone();
    project.term_days = info.term_days;
    project.validate()?;
    Ok(project)
}

/// The rows of `file`, in the order the budget needs them: partidas and titles first, then the
/// inputs and subpartidas their analyses use, then the analyses, then the gastos generales and
/// the pie. Each group is one batch; the ids come back with the budget read after the group.
async fn write(repository: &BudgetRepository, file: &ProjectFile) -> Result<(), DbError> {
    let missing = |what: String| DbError::from(Rule::ProjectFileInconsistent(what));

    // Partidas and titles: one transaction, codes make the hierarchy.
    let mut items: Vec<_> = file.items.iter().collect();
    items.sort_unstable_by(|a, b| a.code.cmp(&b.code));
    let rows = items.iter().map(|item| SheetRow { code: item.code.clone(), name: item.name.clone(), unit: item.unit.clone(), quantity: None, title: item.title }).collect();
    let snapshot = repository.apply(BudgetChange::Import { rows, mode: ImportMode::Update }).await?;
    // The project was empty and the import keeps the order (it only closes holes): the file's
    // rows, sorted, are the budget's one by one.
    let codes: HashMap<&str, RecordId> = items.into_iter().map(|item| item.code.as_str()).zip(snapshot.items.iter().filter(|item| !item.code.is_empty()).map(|item| item.id.clone())).collect();

    // Inputs, with their types and indices.
    let inputs = file
        .inputs
        .iter()
        .map(|input| BudgetChange::CreateInput {
            name: input.name.clone(),
            unit: input.unit.clone(),
            kind: RecordId::new("input_type", input.kind.as_str()),
            price: input.price,
            index: input.index.clone(),
        })
        .collect();
    let snapshot = repository.apply_all_to(&snapshot, inputs).await?;
    // By the catalog's key (trimmed, lower case): an input takes the catalog's spelling of its
    // name when the catalog already has it (`ARENA` for the file's `Arena`).
    let input_key = |name: &str| name.trim().to_lowercase();
    let input_ids: HashMap<String, RecordId> = snapshot.inputs.iter().map(|input| (input_key(&input.name), input.id.clone())).collect();

    // Subpartidas.
    let subitems = file
        .subitems
        .iter()
        .map(|item| BudgetChange::SaveItem { id: None, parent: None, kind: ItemKind::Subitem, code: None, name: item.name.clone(), unit: item.unit.clone(), productivity: item.productivity })
        .collect();
    let snapshot = repository.apply_all_to(&snapshot, subitems).await?;
    let mut subitem_ids: HashMap<&str, RecordId> = HashMap::default();
    for item in &snapshot.subitems {
        subitem_ids.insert(item.item.as_str(), item.id.clone());
    }

    // Yields, specs and measurements, only where they differ from what the rows came as.
    let mut details = Vec::new();
    let mut detail = |id: &RecordId, productivity: f64, hours: f64, specs: &str, quantities: &[MeasureInfo], steel: &[SteelInfo], current: (f64, f64)| {
        if productivity != current.0 || hours != current.1 {
            details.push(BudgetChange::SaveYield { item: id.clone(), productivity, hours });
        }
        if !specs.is_empty() {
            details.push(BudgetChange::SaveSpecs { item: id.clone(), text: specs.to_owned() });
        }
        if !quantities.is_empty() {
            let rows = quantities
                .iter()
                .map(|m| Measurement {
                    description: m.description.clone(),
                    times: Amount::new(m.times),
                    count: Amount::new(m.count),
                    length: m.length.map(Amount::new),
                    width: m.width.map(Amount::new),
                    height: m.height.map(Amount::new),
                    formula: m.formula.clone(),
                })
                .collect();
            details.push(BudgetChange::Measurements { item: id.clone(), rows, expected: Vec::new() });
        }
        if !steel.is_empty() {
            let rows = steel
                .iter()
                .map(|row| SteelRow {
                    description: row.description.clone(),
                    similar: Amount::new(row.similar),
                    count: Amount::new(row.count),
                    bar: row.bar.clone(),
                    weight: Amount::new(row.weight),
                    length: Amount::new(row.length),
                    hooks: row.hooks,
                    hook_count: Amount::new(row.hook_count),
                    hook_length: Amount::new(row.hook_length),
                    splices: row.splices,
                    splice_count: Amount::new(row.splice_count),
                    splice_length: Amount::new(row.splice_length),
                })
                .collect();
            details.push(BudgetChange::Steel { item: id.clone(), rows, expected: Vec::new() });
        }
    };
    let current_items: HashMap<&RecordId, (f64, f64)> = snapshot.items.iter().chain(&snapshot.subitems).map(|item| (&item.id, (item.productivity.get(), item.hours_per_day.get()))).collect();
    for item in &file.items {
        let id = codes.get(item.code.as_str()).ok_or_else(|| missing(format!("partida {}", item.code)))?;
        let current = current_items.get(id).copied().unwrap_or((1., 8.));
        detail(id, item.productivity, item.hours, &item.specs, &item.quantities, &item.steel, current);
    }
    for item in &file.subitems {
        let id = subitem_ids.get(item.name.as_str()).ok_or_else(|| missing(format!("subpartida {}", item.name)))?;
        let current = current_items.get(id).copied().unwrap_or((1., 8.));
        detail(id, item.productivity, item.hours, &item.specs, &[], &[], current);
    }
    repository.send_all(details).await?;

    // Analyses: the input is the project's input of that name, its type the one the file gives.
    let kinds: HashMap<&str, &str> = file.inputs.iter().map(|input| (input.name.as_str(), input.kind.as_str())).collect();
    let owner = |item: &str, subitem: bool| -> Result<RecordId, DbError> {
        if subitem { subitem_ids.get(item).cloned().ok_or_else(|| missing(format!("subpartida {item}"))) } else { codes.get(item).cloned().ok_or_else(|| missing(format!("partida {item}"))) }
    };
    let mut acus = Vec::with_capacity(file.acus.len());
    for row in &file.acus {
        let input = input_ids.get(&input_key(&row.input)).cloned().ok_or_else(|| missing(format!("insumo {}", row.input)))?;
        let kind = kinds.get(row.input.as_str()).copied().unwrap_or("material");
        acus.push(BudgetChange::AddAcu {
            item: owner(&row.item, row.subitem)?,
            input: Some(input),
            kind: RecordId::new("input_type", kind),
            name: row.input.clone(),
            unit: String::new(),
            price: 0.,
            quantity: row.quantity,
            crew: row.crew,
            waste: row.waste,
            index: None,
        });
    }
    repository.send_all(acus).await?;

    // Subpartidas used inside the analyses.
    let mut subs = Vec::with_capacity(file.subs.len());
    for row in &file.subs {
        let sub = owner(&row.sub, row.sub_is_subitem)?;
        subs.push(BudgetChange::AddSub { item: owner(&row.item, row.subitem)?, sub: Some(sub), source: None, name: String::new(), unit: String::new(), quantity: row.quantity, waste: row.waste });
    }
    repository.send_all(subs).await?;

    // Gastos generales, in order: each line goes last.
    let mut overheads = Vec::with_capacity(file.overheads.len());
    for line in &file.overheads {
        let section = match line.section.as_str() {
            "fixed" => OverheadSection::Fixed,
            "variable" => OverheadSection::Variable,
            other => return Err(missing(format!("sección {other}"))),
        };
        let kind = match line.kind.as_str() {
            "title" => OverheadKind::Title,
            "subtitle" => OverheadKind::Subtitle,
            "row" => OverheadKind::Row,
            other => return Err(missing(format!("gasto {other}"))),
        };
        overheads.push(BudgetChange::SaveOverhead {
            id: None,
            section,
            at: None,
            kind,
            name: line.name.clone(),
            unit: line.unit.clone(),
            quantity: line.quantity,
            months: line.months,
            share: line.share,
            price: line.price,
        });
    }
    repository.send_all(overheads).await?;

    // The pie, in order.
    let footer = file
        .footer
        .iter()
        .map(|line| BudgetChange::SaveFooter {
            id: None,
            at: None,
            alias: line.alias.clone(),
            name: line.name.clone(),
            method: FooterMethod::of(&line.method),
            value: line.value,
            formula: line.formula.clone(),
            highlight: line.highlight,
            index: line.index.clone(),
        })
        .collect();
    repository.send_all(footer).await?;

    if let Some(formula) = &file.formula {
        repository.save_formula_settings(formula.area, formula.month.clone()).await?;
    }
    if let Some(schedule) = &file.schedule {
        let (calendar, tasks) = schedule_of(schedule, &codes);
        let limits = Limits { crews: schedule.crews_limit, workers: schedule.workers_limit, machines: schedule.machines_limit, least: schedule.workers_least };
        repository.import_schedule(&calendar, limits, &tasks).await?;
    }
    Ok(())
}

/// The file's cronograma with the new project's ids. What does not read (a wrong date, an
/// unknown kind, a code the file lacks) is left out, as the schedule's own read does.
fn schedule_of(schedule: &ScheduleInfo, codes: &HashMap<&str, RecordId>) -> (Calendar, Vec<(RecordId, TaskSettings)>) {
    let holidays = schedule.holidays.iter().filter_map(|text| Date::parse(text)).collect();
    let calendar = Calendar::new(schedule.week, holidays).unwrap_or_default();
    let tasks = schedule
        .tasks
        .iter()
        .filter_map(|task| {
            let links = task
                .links
                .iter()
                .filter_map(|link| Some(Link { from: codes.get(link.from.as_str())?.clone(), kind: LinkKind::from_key(&link.kind)?, lag: link.lag, calendar: link.calendar && link.lag != 0 }))
                .collect();
            let settings = TaskSettings { days: task.days, crews: task.crews, links, start: task.start.as_deref().and_then(Date::parse), progress: task.progress.clamp(0., 100.) };
            Some((codes.get(task.item.as_str())?.clone(), settings))
        })
        .collect();
    (calendar, tasks)
}
