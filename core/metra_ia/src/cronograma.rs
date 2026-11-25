//! The schedule: the assistant reads every partida with its metrado, rendimiento, the
//! cuadrilla of its ACU and what the schedule says of it (days, crews, predecesoras, dates,
//! holgura), answers questions about the plan and proposes each partida's days, crews,
//! predecesoras (FC, CC, FF, CF with their lag), inicio («no antes de»), fin (which gives the
//! days) and avance. The same data go out as a text for any other AI chat (`export`), asking
//! for the whole schedule or only its predecesoras (`Request`), and its JSON comes back as a
//! file or pasted (`import`), read and checked here, with no AI. The answer says which of the
//! two it is (`tipo`) and only that is applied. From another AI only days, crews and
//! predecesoras are taken: Metra works out every date itself (its inicio and fin are only read to
//! say where that AI thought the works end). The data tells the plazo del proyecto and the daily
//! limits, so an answer can keep to them. Nothing is saved until the user applies it.

use std::fmt::Write as _;
use std::path::Path;

use metra_core::comun::RecordId;
use rustc_hash::{FxHashMap, FxHashSet};
use serde_json::{Value, json};

use crate::{AiClient, AiError, PreviewLine, Tone, profile::AssistantProfile, text};
use metra_core::cronograma::{Date, MAX_CREWS, MAX_DAYS, MIN_RATE, Plan, ScheduleData, TaskSettings, check_cycle, crews_at_work, needed_crews, parse_links, span, write_links};
use metra_core::presupuesto::format::display_code;
use metra_core::presupuesto::{IndexedSnapshot, InputType};

/// The profile id of this assistant (`cronograma.yaml`).
pub const PROFILE: &str = "cronograma";

/// What the assistant answers: text for the user and each partida's new settings.
pub struct ScheduleProposal {
    pub answer: String,
    pub notes: String,
    /// How many proposed rows were left out because they are not valid.
    pub dropped: usize,
    pub lines: Vec<PreviewLine>,
    pub tasks: Vec<ProposedTask>,
    /// What of it is applied: everything from the assistant; from another AI, what it says it
    /// is (`Request::parts`).
    pub parts: Parts,
    /// The last fin another AI wrote: where it thought the works end (Metra works it out again).
    pub finish: Option<Date>,
}

/// One partida's new settings.
pub struct ProposedTask {
    pub id: RecordId,
    pub settings: TaskSettings,
    /// The answer set the «no antes de» (else it stays as the schedule has it when applied).
    sets_start: bool,
    /// The answer set the avance (else it stays as typed when applied).
    sets_progress: bool,
}

/// What another AI may be asked for: the whole schedule or only its predecesoras. Each one says
/// it in its instruction (the profile's `requests`), has its answer's shape (`export_schema`)
/// and is applied with its `Parts`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Request {
    /// Days, crews and predecesoras of every partida, ending within the plazo del proyecto.
    Complete,
    /// Only the predecesoras, in a logical order of the works.
    Links,
}

impl Request {
    pub const ALL: [Self; 2] = [Self::Complete, Self::Links];

    /// Its name in the profile's `requests`.
    pub fn key(self) -> &'static str {
        match self {
            Self::Complete => "complete",
            Self::Links => "links",
        }
    }

    /// What its answer calls it (`tipo`), so the file says what it holds.
    pub fn tag(self) -> &'static str {
        match self {
            Self::Complete => "completo",
            Self::Links => "predecesoras",
        }
    }

    /// The instruction it sends, as the profile words it (the AI's language).
    pub fn instruction(self, profile: &AssistantProfile) -> &str {
        profile.requests.get(self.key()).map_or("", |text| text.trim())
    }

    /// What of its answer is applied: never dates (Metra works them out from days and links).
    pub fn parts(self) -> Parts {
        match self {
            Self::Complete => Parts { durations: true, links: true, ..Parts::NONE },
            Self::Links => Parts { links: true, ..Parts::NONE },
        }
    }

    /// What an answer is: its `tipo`, else a row with days makes it complete.
    fn of(answer: &Value) -> Self {
        match answer["tipo"].as_str().map(str::trim) {
            Some(tag) if tag.eq_ignore_ascii_case(Self::Links.tag()) => Self::Links,
            Some(tag) if tag.eq_ignore_ascii_case(Self::Complete.tag()) => Self::Complete,
            _ if answer["actions"].as_array().is_some_and(|rows| rows.iter().any(|row| !row["days"].is_null())) => Self::Complete,
            _ => Self::Links,
        }
    }
}

/// What of a proposal is applied: days and crews (a fin gives days), predecesoras, «no antes
/// de», avance. The rest stays as the schedule has it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Parts {
    pub durations: bool,
    pub links: bool,
    pub start: bool,
    pub progress: bool,
}

impl Parts {
    pub const ALL: Self = Self { durations: true, links: true, start: true, progress: true };
    pub const NONE: Self = Self { durations: false, links: false, start: false, progress: false };
}

impl ScheduleProposal {
    /// The settings to save: the `parts` of what the answer set, over what the schedule has
    /// `now` (it may have changed since it was asked). A partida left as it is is not saved.
    pub fn to_save(&self, now: Option<&FxHashMap<RecordId, TaskSettings>>, parts: Parts) -> Vec<(RecordId, TaskSettings)> {
        self.tasks
            .iter()
            .filter_map(|task| {
                let current = now.and_then(|tasks| tasks.get(&task.id)).cloned().unwrap_or_default();
                let mut settings = current.clone();
                if parts.durations {
                    (settings.days, settings.crews) = (task.settings.days, task.settings.crews);
                }
                if parts.links {
                    settings.links.clone_from(&task.settings.links);
                }
                if parts.start && task.sets_start {
                    settings.start = task.settings.start;
                }
                if parts.progress && task.sets_progress {
                    settings.progress = task.settings.progress;
                }
                (settings != current).then(|| (task.id.clone(), settings))
            })
            .collect()
    }

    /// What the assistant said and proposed, as the memory keeps it for later requests.
    pub fn summary(&self) -> String {
        crate::format_summary(&self.answer, &self.lines, &self.notes)
    }
}

fn schema() -> Value {
    json!({
        "type": "object",
        "additionalProperties": false,
        "required": ["answer", "actions", "notes"],
        "properties": {
            "answer": { "type": "string", "description": "respuesta al usuario; breve" },
            "actions": {
                "type": "array",
                "items": {
                    "type": "object",
                    "additionalProperties": false,
                    "required": ["code", "days", "crews", "links", "start", "finish", "progress"],
                    "properties": {
                        "code": { "type": "string", "description": "código de la partida como se muestra, por ejemplo 2.3.1" },
                        "days": { "type": "integer", "description": "días laborables; 0 = hito; -1 = calcular con metrado ÷ (rendimiento × cuadrillas)" },
                        "crews": { "type": "number", "description": "incidencia: cuadrillas al día (1 si no se indica; 0.3 = parte del día, 2 = dos a la vez); solo cuenta cuando days es -1" },
                        "links": { "type": "string", "description": "predecesoras separadas por ;, como 2.1FC+2; 2.2CC; 2.3FC+7dc (dc: días calendario); vacío = sin predecesoras" },
                        "start": { "type": "string", "description": "inicio: no comenzar antes de esta fecha, dd/mm/aaaa; vacío = no cambiar; - = quitarla (manda la predecesora)" },
                        "finish": { "type": "string", "description": "fin: fecha dd/mm/aaaa del último día; da los días laborables desde el inicio y reemplaza days; vacío = usar days" },
                        "progress": { "type": "number", "description": "avance real en %, de 0 a 100; -1 = no cambiar" }
                    }
                }
            },
            "notes": { "type": "string", "description": "supuestos o advertencias; vacío si no hay" }
        }
    })
}

/// What another AI answers for `request`: what it is (`tipo`), notes and one row per partida;
/// only predecesoras when that is all it is asked for.
fn export_schema(request: Request) -> Value {
    let code = json!({ "type": "string", "description": "código de la partida [P] como se muestra, por ejemplo 2.3.1" });
    let links = json!({ "type": "string", "description": "todas sus predecesoras separadas por ;, como 2.1FC+2; 2.2CC; 2.3FC+7dc (dc: días calendario); vacío = sin predecesoras" });
    let row = match request {
        Request::Complete => json!({
            "type": "object",
            "additionalProperties": false,
            "required": ["code", "days", "crews", "links", "start", "finish"],
            "properties": {
                "code": code,
                "days": { "type": "integer", "description": "días laborables; 0 = hito; -1 = calcular con metrado ÷ (rendimiento × cuadrillas)" },
                "crews": { "type": "number", "description": "cuadrillas al día (1 si no se indica; 2 = dos a la vez; 0.5 = medio día)" },
                "links": links,
                "start": { "type": "string", "description": "inicio que resulta, dd/mm/aaaa (informativo: Metra recalcula las fechas con los días y las predecesoras)" },
                "finish": { "type": "string", "description": "fin que resulta, dd/mm/aaaa (informativo)" }
            }
        }),
        Request::Links => json!({
            "type": "object",
            "additionalProperties": false,
            "required": ["code", "links"],
            "properties": { "code": code, "links": links }
        }),
    };
    json!({
        "type": "object",
        "additionalProperties": false,
        "required": ["tipo", "actions", "notes"],
        "properties": {
            "tipo": { "type": "string", "enum": [request.tag()] },
            "actions": { "type": "array", "description": "una fila por cada partida [P]", "items": row },
            "notes": { "type": "string", "description": "supuestos, si cabe en el plazo o advertencias; vacío si no hay" }
        }
    })
}

/// The data of the schedule as text: the start, the calendar, and each row of the budget.
pub fn data_text(project: &str, snapshot: &IndexedSnapshot, data: &ScheduleData, plan: &Plan) -> String {
    let shown: FxHashMap<&RecordId, String> = snapshot.items.iter().map(|item| (&item.id, display_code(&item.code))).collect();
    const WEEK: [&str; 7] = ["lun", "mar", "mié", "jue", "vie", "sáb", "dom"];
    let week = data.calendar.week();
    let workdays: Vec<&str> = WEEK.iter().enumerate().filter(|(day, _)| week & (1 << day) != 0).map(|(_, name)| *name).collect();
    let start = data.start.unwrap_or(plan.start);
    let length = span(plan, start);
    let term = match data.term {
        Some(term) => {
            let end = start.add_days(i32::try_from(term).unwrap_or(i32::MAX).saturating_sub(1));
            let fits = if length <= i32::try_from(term).unwrap_or(i32::MAX) { "cabe".to_owned() } else { format!("se pasa por {} días", i64::from(length) - i64::from(term)) };
            format!("{term} días calendario, hasta el {} (el cronograma dura {length}: {fits})", end.display())
        }
        None => "sin plazo".to_owned(),
    };
    let limits = data.limits;
    let limit = |value: Option<f64>| value.map_or_else(|| "sin límite".to_owned(), trimmed);
    let critical = plan.tasks.iter().flatten().filter(|task| task.critical && !task.title).count();
    let mut text = format!(
        "Proyecto: {project}\nInicio de obra: {}\nFin calculado: {} ({} días laborables, {length} calendario; {critical} partidas críticas)\nPlazo del proyecto: {term}\nLímites diarios: obreros {}, equipos {}, cuadrillas por partida {}, mínimo de obreros {}\nDías laborables: {}; feriados: {}\n\nFilas (código [T] título o [P] partida | unidad | metrado | rendimiento por día | cuadrilla del ACU por cuadrilla | días | origen de los días | cuadrillas | predecesoras | inicio – fin | holgura | no antes de | avance %):",
        plan.start.display(),
        plan.finish.display(),
        plan.workdays,
        limit(limits.workers),
        limit(limits.machines),
        limits.crews.map_or_else(|| "sin límite".to_owned(), |crews| crews.to_string()),
        limit(limits.least),
        workdays.join(", "),
        data.calendar.holidays().len()
    );
    for (at, item) in snapshot.items.iter().enumerate() {
        let code = &shown[&item.id];
        if item.is_title() {
            let _ = write!(text, "\n{code} [T] {}", item.item);
            continue;
        }
        let settings = data.tasks.get(&item.id);
        let crew: Vec<String> = snapshot
            .acu_rows(&item.id)
            .filter(|row| row.crew_size.get() > 0.)
            .filter_map(|row| snapshot.input(&row.input_id).filter(|input| InputType::uses_crew(&input.type_id)).map(|input| format!("{} {}", trimmed(row.crew_size.get()), input.name)))
            .collect();
        let (days, origin, dates, float) = match plan.tasks.get(at).and_then(Option::as_ref) {
            Some(task) => (
                task.days.to_string(),
                if settings.and_then(|settings| settings.days).is_some() { "escritos" } else { "por rendimiento" },
                format!("{} – {}", task.start.display(), task.finish.display()),
                format!("{}{}", task.total_float, if task.critical { " crítica" } else { "" }),
            ),
            None => (String::new(), "", String::new(), String::new()),
        };
        let links = settings.map(|settings| write_links(&settings.links, |id| shown.get(id).map(String::as_str))).unwrap_or_default();
        let _ = write!(
            text,
            "\n{code} [P] {} | {} | {} | {} | {} | {days} | {origin} | {} | {} | {dates} | {float} | {} | {}",
            item.item,
            if item.unit.is_empty() { "sin unidad" } else { &item.unit },
            trimmed(item.total_quantity.get()),
            if item.productivity.get() > 0. { trimmed(item.productivity.get()) } else { "sin rendimiento".into() },
            if crew.is_empty() { "sin cuadrilla".into() } else { crew.join(" + ") },
            trimmed(crews_at_work(item, settings)),
            if links.is_empty() { "-" } else { &links },
            settings.and_then(|settings| settings.start).map_or_else(|| "-".to_owned(), Date::display),
            trimmed(settings.map_or(0., |settings| settings.progress)),
        );
    }
    text
}

/// A number with what decimals it needs (up to 2).
fn trimmed(value: f64) -> String {
    let text = format!("{value:.2}");
    text.trim_end_matches('0').trim_end_matches('.').to_owned()
}

/// The data and the instructions for another AI (ChatGPT, Gemini...): a file to upload to any
/// chat (or text to paste), whose JSON answer, as a file or pasted, comes back with `import`.
/// The instructions are the profile's `export`, with what `request` asks and its answer's shape.
pub fn export(profile: &AssistantProfile, data: &str, request: Request) -> String {
    let schema = serde_json::to_string_pretty(&export_schema(request)).unwrap_or_default();
    let instruction = request.instruction(profile);
    let request = if instruction.is_empty() { profile.export_request.trim() } else { instruction };
    // `{data}` last: the project's own texts are never read as placeholders.
    profile.export.replace("{schema}", &schema).replace("{request}", request).replace("{data}", data)
}

/// Another AI's answer, a `.json` file or pasted text: the JSON in it (text around it is ignored).
pub fn import(pasted: &str, snapshot: &IndexedSnapshot, data: &ScheduleData, plan: &Plan) -> Result<ScheduleProposal, AiError> {
    let (start, end) = (pasted.find('{'), pasted.rfind('}'));
    let json = match (start, end) {
        (Some(start), Some(end)) if start < end => &pasted[start..=end],
        _ => return Err(AiError::Format("no JSON".into())),
    };
    let answer: Value = serde_json::from_str(json).map_err(|error| AiError::Format(error.to_string()))?;
    let request = Request::of(&answer);
    parse(&answer, snapshot, data, plan, Some(request))
}

/// Checks each proposed row against the budget and what the schedule says: a partida's code,
/// days and crews in range, predecesoras that exist and close no cycle with the rest, real dates
/// (a fin on or after its inicio: the written one, else the planned one) and an avance of 0–100.
/// From another AI (`from`: what it was asked) only what that request applies is read, and no
/// date: its fin is kept only to say where it thought the works end.
fn parse(answer: &Value, snapshot: &IndexedSnapshot, data: &ScheduleData, plan: &Plan, from: Option<Request>) -> Result<ScheduleProposal, AiError> {
    let actions = answer["actions"].as_array().ok_or(AiError::MissingActions)?;
    let parts = from.map_or(Parts::ALL, Request::parts);
    let mut proposal = ScheduleProposal { answer: text(answer, "answer"), notes: text(answer, "notes"), dropped: 0, lines: Vec::new(), tasks: Vec::new(), parts, finish: None };
    // Partidas by code, once: a proposal may name every row and each of its predecesoras.
    let partidas: FxHashMap<&str, &RecordId> = snapshot.items.iter().filter(|row| !row.is_title()).map(|row| (row.code.as_str(), &row.id)).collect();
    let resolve = |code: &str| partidas.get(code).map(|id| (*id).clone());
    let shown: FxHashMap<&RecordId, String> = snapshot.items.iter().map(|item| (&item.id, display_code(&item.code))).collect();
    // Where each partida starts in the plan on screen: a fin without an inicio counts from it.
    let planned_start: FxHashMap<&RecordId, Date> = snapshot.items.iter().zip(&plan.tasks).filter_map(|(item, task)| task.as_ref().map(|task| (&item.id, task.start))).collect();
    // What the schedule would say with the rows accepted so far: the cycle check sees them.
    let mut planned = data.tasks.clone();
    let mut seen = FxHashSet::default();
    // A date from the start of the works to as long again after their end: a wrong year (2027
    // for 2025) would leave the months between empty and stretch the valorizado.
    let span = plan.finish.days() - plan.start.days();
    // From the project's start (a holiday before the first working day counts).
    let first = data.start.map_or(plan.start.days(), |start| start.days().min(plan.start.days()));
    let reach = |date: Date| (first..=plan.finish.days() + span.max(30)).contains(&date.days());
    for action in actions {
        let Some(id) = action["code"].as_str().and_then(metra_core::presupuesto::normalize_code).and_then(|code| resolve(&code)) else {
            proposal.dropped += 1;
            continue;
        };
        // One row per partida: a second one for the same partida is left out.
        if !seen.insert(id.clone()) {
            proposal.dropped += 1;
            continue;
        }
        let Some(item) = snapshot.item(&id) else { continue };
        let before = data.tasks.get(&id).cloned().unwrap_or_default();
        if from.is_some() {
            // Another AI's dates only say where it thought the works end.
            if let Some(finish) = action["finish"].as_str().and_then(|text| Date::parse(text.trim())).filter(|date| reach(*date)) {
                proposal.finish = proposal.finish.max(Some(finish));
            }
        }
        // Empty: as it is; «-»: none; else a date within reach (`reach`). Never from another AI.
        let start = match action["start"].as_str().map(str::trim).filter(|_| from.is_none()) {
            None | Some("") => Ok((before.start, false)),
            Some("-") => Ok((None, true)),
            Some(text) => Date::parse(text).filter(|date| reach(*date)).map(|date| (Some(date), true)).ok_or(()),
        };
        let progress = match action["progress"].as_f64().filter(|_| from.is_none()) {
            None => Ok((before.progress, false)),
            Some(progress) if progress < 0. => Ok((before.progress, false)),
            Some(progress) if progress <= 100. => Ok((progress, true)),
            Some(_) => Err(()),
        };
        let (Ok((start, sets_start)), Ok((progress, sets_progress))) = (start, progress) else {
            proposal.dropped += 1;
            continue;
        };
        // A fin gives the working days from the inicio; without one, the days written (none
        // written: from the rendimiento). Another AI's fin is not read here (`finish`).
        let days = match action["finish"].as_str().map(str::trim).filter(|text| !text.is_empty() && from.is_none()) {
            Some(text) => {
                let from = start.or_else(|| planned_start.get(&id).copied());
                match (Date::parse(text).filter(|date| reach(*date)), from) {
                    (Some(finish), Some(from)) => data.calendar.workdays_between(from, finish).ok_or(()).map(Some),
                    _ => Err(()),
                }
            }
            None => match action["days"].as_i64() {
                Some(days) if days < 0 => Ok(None),
                Some(days) if days <= i64::from(MAX_DAYS) => Ok(Some(days as u32)),
                None if action["days"].is_null() && !parts.durations => Ok(before.days),
                _ => Err(()),
            },
        };
        let Ok(days) = days else {
            proposal.dropped += 1;
            continue;
        };
        let crews = action["crews"].as_f64().filter(|crews| (MIN_RATE..=f64::from(MAX_CREWS)).contains(crews)).filter(|crews| *crews != 1.);
        let Ok(links) = parse_links(action["links"].as_str().unwrap_or_default(), &id, resolve) else {
            proposal.dropped += 1;
            continue;
        };
        let waits_for = |at: &RecordId| planned.get(at).map_or(&[][..], |task| task.links.as_slice());
        let code = |at: &RecordId| shown.get(at).cloned().unwrap_or_default();
        if check_cycle(&id, &links, waits_for, code).is_err() {
            proposal.dropped += 1;
            continue;
        }
        let crews = if parts.durations { crews } else { before.crews };
        let settings = TaskSettings { days, crews, links, start, progress };
        if settings.check().is_err() || settings == before {
            if settings != before {
                proposal.dropped += 1;
            }
            continue;
        }
        let mut said = Vec::new();
        if parts.durations {
            match settings.days {
                Some(days) => said.push(match needed_crews(item, Some(&settings)) {
                    Some(needed) => format!("{days} días ({} cuadrillas)", trimmed(needed)),
                    None => format!("{days} días"),
                }),
                None => said.push(format!("días por rendimiento × {} cuadrillas al día", trimmed(settings.crews.unwrap_or(1.)))),
            }
        }
        let written = write_links(&settings.links, |at| shown.get(at).map(String::as_str));
        said.push(if written.is_empty() { "sin predecesoras".into() } else { format!("después de {written}") });
        if sets_start {
            said.push(settings.start.map_or_else(|| "sin «no antes de»".to_owned(), |date| format!("no antes del {}", date.display())));
        }
        if sets_progress {
            said.push(format!("avance {} %", trimmed(settings.progress)));
        }
        proposal.lines.push(PreviewLine { tone: Tone::Update, label: format!("{} {}", code(&id), item.item), text: said.join(", "), amount: None });
        planned.insert(id.clone(), settings.clone());
        proposal.tasks.push(ProposedTask { id, settings, sets_start, sets_progress });
    }
    Ok(proposal)
}

pub async fn propose(client: &AiClient, folder: &Path, data_text: &str, snapshot: &IndexedSnapshot, data: &ScheduleData, plan: &Plan, instruction: &str) -> Result<ScheduleProposal, AiError> {
    let profile = AssistantProfile::load(folder, PROFILE)?;
    let request = format!(
        "{data_text}

Instrucción del usuario:
{}",
        instruction.trim()
    );
    let answer = client.structured(&profile, &request, schema()).await?;
    parse(&answer, snapshot, data, plan, None)
}

#[cfg(test)]
mod tests {
    use super::*;
    use metra_core::cronograma::{Calendar, Date, schedule};
    use metra_core::presupuesto::{Amount, BudgetItem, BudgetSnapshot, Sheet};
    use std::sync::Arc;

    fn item(code: &str, kind: &str) -> BudgetItem {
        BudgetItem {
            id: RecordId::new("project_item", code),
            item: format!("Fila {code}"),
            code: code.to_owned(),
            kind: kind.into(),
            parent: code.rsplit_once('.').map(|(parent, _)| RecordId::new("project_item", parent)),
            unit: "m3".into(),
            specs: String::new(),
            productivity: Amount::new(10.),
            hours_per_day: Amount::new(8.),
            total_quantity: Amount::new(100.),
            unit_cost: Amount::default(),
            total_cost: Amount::default(),
            quantities: Vec::new(),
            steel: Vec::new(),
        }
    }

    #[test]
    fn a_pasted_answer_is_checked_like_the_assistants() {
        let items = vec![item("01", "title"), item("01.01", "item"), item("01.02", "item")];
        let snapshot = IndexedSnapshot::new(BudgetSnapshot {
            project: RecordId::new("projects", "p"),
            sheet: Arc::new(Sheet { items, ..Default::default() }),
            overhead: Default::default(),
            footer: Default::default(),
            footer_templates: Default::default(),
            overhead_templates: Default::default(),
            steel_bars: Default::default(),
        });
        let data = ScheduleData {
            start: Date::parse("2026-01-05"),
            end: None,
            term: None,
            limits: Default::default(),
            calendar: Calendar::default(),
            resource_limits: Vec::new(),
            tasks: FxHashMap::default(),
        };
        let plan = schedule(&snapshot.items, &data.tasks, &data.calendar, Date::parse("2026-01-05").unwrap());
        let text = data_text("Casa", &snapshot, &data, &plan);
        assert!(text.contains("1.1 [P] Fila 01.01 | m3 | 100 | 10 | sin cuadrilla | 10 | por rendimiento | 1 | -"), "{text}");
        assert!(text.contains("Plazo del proyecto: sin plazo") && text.contains("obreros sin límite"), "{text}");
        let limited = ScheduleData { term: Some(10), limits: metra_core::cronograma::Limits { workers: Some(12.), ..Default::default() }, ..data.clone() };
        let text_limited = data_text("Casa", &snapshot, &limited, &plan);
        assert!(text_limited.contains("10 días calendario, hasta el 14/01/2026") && text_limited.contains("se pasa por") && text_limited.contains("obreros 12"), "{text_limited}");
        let profile = AssistantProfile::parse(AssistantProfile::builtin_text("cronograma").unwrap()).unwrap();
        let exported = export(&profile, &text, Request::Links);
        assert!(exported.contains("solo las predecesoras") && exported.contains(&text), "{exported}");
        assert!(!exported.contains("{schema}") && !exported.contains("{request}"));
        assert!(exported.contains("\"predecesoras\"") && !exported.contains("\"days\""), "only links are asked for");
        let complete = export(&profile, &text, Request::Complete);
        assert!(complete.contains("\"completo\"") && complete.contains("\"days\"") && complete.contains("plazo"), "{complete}");
        assert!(Request::ALL.iter().all(|request| !request.instruction(&profile).is_empty()), "every request is in the profile");
        // 1.2 after 1.1 in 5 days (2 crews); a title, an unknown code and a cycle are left out.
        let pasted = r#"Claro, aquí está: {"answer": "Listo", "notes": "", "actions": [
            {"code": "1.2", "days": 5, "crews": 1, "links": "1.1FC+1"},
            {"code": "1", "days": 3, "crews": 1, "links": ""},
            {"code": "9.9", "days": 3, "crews": 1, "links": ""},
            {"code": "1.1", "days": -1, "crews": 1, "links": "1.2CC"},
            {"code": "1.2", "days": 8, "crews": 1, "links": ""}
        ]} ¡Suerte!"#;
        let proposal = import(pasted, &snapshot, &data, &plan).unwrap();
        assert_eq!(proposal.parts, Request::Complete.parts(), "rows with days: a complete schedule");
        assert_eq!(proposal.dropped, 4, "a second row for 1.2 too");
        assert_eq!(proposal.tasks.len(), 1);
        let task = &proposal.tasks[0];
        assert_eq!(task.id, RecordId::new("project_item", "01.02"));
        assert_eq!(task.settings.days, Some(5));
        assert_eq!(proposal.lines[0].text, "5 días (2 cuadrillas), después de 1.1FC+1");
        assert!(import("sin json", &snapshot, &data, &plan).is_err());
        // Without inicio or avance the ones typed by then stay.
        let mut now = FxHashMap::default();
        now.insert(task.id.clone(), TaskSettings { progress: 40., start: Date::parse("2026-02-02"), ..TaskSettings::default() });
        let saved = proposal.to_save(Some(&now), Parts::ALL);
        assert_eq!((saved[0].1.progress, saved[0].1.start), (40., Date::parse("2026-02-02")));
        // Only the predecesoras: the days stay as they are.
        let links = proposal.to_save(Some(&now), Request::Links.parts());
        assert_eq!((links[0].1.days, links[0].1.links.len(), links[0].1.progress), (None, 1, 40.));
        assert!(proposal.to_save(Some(&now), Parts::NONE).is_empty(), "nothing applied: nothing saved");
        // Only predecesoras: the file says so, and the days and crews stay as they are.
        let links_only = r#"{"tipo": "predecesoras", "notes": "", "actions": [{"code": "1.2", "links": "1.1FC"}]}"#;
        let proposal = import(links_only, &snapshot, &data, &plan).unwrap();
        assert_eq!((proposal.parts, proposal.dropped), (Request::Links.parts(), 0));
        let mut typed = now.clone();
        typed.get_mut(&task.id).unwrap().days = Some(9);
        let saved = proposal.to_save(Some(&typed), proposal.parts);
        assert_eq!((saved[0].1.days, saved[0].1.links.len(), saved[0].1.progress), (Some(9), 1, 40.));
        assert_eq!(proposal.lines[0].text, "después de 1.1FC");
        // From another AI the dates are never kept: Metra works them out. Its last fin says where
        // it thought the works end.
        let dated = r#"{"tipo": "completo", "notes": "", "actions": [
            {"code": "1.1", "days": 6, "crews": 1, "links": "", "start": "12/01/2026", "finish": "17/01/2026"},
            {"code": "1.2", "days": 3, "crews": 1, "links": "1.1FC", "start": "19/01/2026", "finish": "21/01/2026"}
        ]}"#;
        let proposal = import(dated, &snapshot, &data, &plan).unwrap();
        assert_eq!((proposal.dropped, proposal.finish), (0, Date::parse("2026-01-21")));
        let saved = proposal.to_save(None, proposal.parts);
        assert_eq!(saved[0].1, TaskSettings { days: Some(6), ..TaskSettings::default() }, "no «no antes de»");
        // The assistant's own answer: inicio, fin and avance. Monday to Saturday, from Monday 12
        // to Saturday 17 January is six working days; a fin before its inicio, a bad date or an
        // avance over 100 is left out.
        let panel = |text: &str| parse(&serde_json::from_str(text).unwrap(), &snapshot, &data, &plan, None).unwrap();
        let proposal = panel(
            r#"{"answer": "", "notes": "", "actions": [
            {"code": "1.1", "days": 3, "crews": 1, "links": "", "start": "12/01/2026", "finish": "17/01/2026", "progress": 25},
            {"code": "1.2", "days": 3, "crews": 1, "links": "", "start": "", "finish": "01/01/2026", "progress": -1}
        ]}"#,
        );
        assert_eq!(proposal.dropped, 1, "1.2 would end before it starts (5 January)");
        let saved = proposal.to_save(Some(&now), Parts::ALL);
        assert_eq!(saved[0].1, TaskSettings { days: Some(6), start: Date::parse("2026-01-12"), progress: 25., ..TaskSettings::default() });
        assert_eq!(proposal.lines[0].text, "6 días (1.67 cuadrillas), sin predecesoras, no antes del 12/01/2026, avance 25 %");
        for bad in [r#""start": "31/02/2026", "finish": "", "progress": 0"#, r#""start": "12/01/2028", "finish": "", "progress": 0"#, r#""start": "", "finish": "", "progress": 120"#] {
            let answer = format!(r#"{{"answer": "", "notes": "", "actions": [{{"code": "1.1", "days": 3, "crews": 1, "links": "", {bad}}}]}}"#);
            assert_eq!(panel(&answer).dropped, 1, "{bad}");
        }
    }
}
