//! MSPDI XML export (`SaveVersion` 14) for Microsoft Project, ProjectLibre and GanttProject.

use std::fmt::Write;

use metra_comun::RecordId;
use rustc_hash::FxHashMap;

use super::DAY_MINUTES;
use crate::dependencias::LinkKind;
use crate::insumos::type_rank;
use crate::modelo::ScheduleData;
use crate::ruta_critica::Plan;
use metra_datos::costs::item_input_costs;
use metra_datos::format::display_code;
use metra_datos::{BudgetItem, IndexedSnapshot, InputType, is_percent_of_labor};

/// Exports the schedule as strict MSPDI XML (`SaveVersion` 14) without resources or assignments
/// (only titles, partidas, dates, durations and predecessors).
pub fn project_xml(name: &str, items: &[BudgetItem], data: &ScheduleData, plan: &Plan) -> String {
    build_project_xml(name, items, None, data, plan)
}

/// Exports the schedule as strict MSPDI XML (`SaveVersion` 14) including all project resources
/// (`<Resources>`) and per-partida resource assignments (`<Assignments>`).
pub fn project_xml_with_resources(name: &str, snapshot: &IndexedSnapshot, data: &ScheduleData, plan: &Plan) -> String {
    build_project_xml(name, &snapshot.items, Some(snapshot), data, plan)
}

fn build_project_xml(name: &str, items: &[BudgetItem], snapshot: Option<&IndexedSnapshot>, data: &ScheduleData, plan: &Plan) -> String {
    let mut xml = String::with_capacity(1024 + items.len() * if snapshot.is_some() { 1024 } else { 640 });
    let start = data.start.unwrap_or(plan.start);
    let finish = plan.finish.max(start);
    let work_days_per_week = data.calendar.week().count_ones().max(1);
    let days_per_month = work_days_per_week * 4;

    xml.push_str("<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n");
    xml.push_str("<Project xmlns=\"http://schemas.microsoft.com/project\">\n");
    xml.push_str("<SaveVersion>14</SaveVersion>\n");
    xml.push_str("<Name>");
    push_escaped(&mut xml, name);
    xml.push_str("</Name>\n<Title>");
    push_escaped(&mut xml, name);
    let _ = write!(
        xml,
        "</Title>\n\
         <ScheduleFromStart>1</ScheduleFromStart>\n\
         <StartDate>{start}T08:00:00</StartDate>\n\
         <FinishDate>{finish}T17:00:00</FinishDate>\n\
         <CalendarUID>1</CalendarUID>\n\
         <DefaultStartTime>08:00:00</DefaultStartTime>\n\
         <DefaultFinishTime>17:00:00</DefaultFinishTime>\n\
         <MinutesPerDay>{DAY_MINUTES}</MinutesPerDay>\n\
         <MinutesPerWeek>{}</MinutesPerWeek>\n\
         <DaysPerMonth>{days_per_month}</DaysPerMonth>\n\
         <DurationFormat>7</DurationFormat>\n\
         <WorkFormat>2</WorkFormat>\n\
         <HonorConstraints>0</HonorConstraints>\n\
         <NewTasksAreManual>0</NewTasksAreManual>\n",
        DAY_MINUTES * work_days_per_week,
    );

    calendar(&mut xml, data);

    // Precompute normalized OutlineLevel (always >= 1, never jumping by >1 over previous row)
    // and whether each row has children (`next.level > this.level`).
    let mut levels = Vec::with_capacity(items.len());
    let mut prev_level = 0usize;
    for item in items {
        let raw = item.depth().max(1);
        let level = raw.min(prev_level + 1);
        levels.push(level);
        prev_level = level;
    }
    let has_children: Vec<bool> = (0..items.len()).map(|at| levels.get(at + 1).is_some_and(|&next| next > levels[at])).collect();

    // Every item gets a sequential UID/ID (1..=N); map RecordId -> (index, is_summary) so
    // PredecessorLink always points to a valid non-summary task without cycles.
    let uid_map: FxHashMap<&RecordId, (usize, bool)> = items.iter().enumerate().map(|(at, item)| (&item.id, (at, has_children[at]))).collect();

    // Precompute valid, cycle-free predecessor links per item index so ConstraintType knows
    // whether a task is predecessor-driven (ASAP) or free-standing (SNET when start > project_start).
    let valid_links = acyclic_links(items, data, &uid_map, &has_children, plan.cycle.is_some());

    // Project summary task (UID 0, OutlineLevel 0).
    xml.push_str("<Tasks>\n<Task>\n<UID>0</UID>\n<ID>0</ID>\n<Name>");
    push_escaped(&mut xml, name);
    let _ = write!(
        xml,
        "</Name>\n\
         <Active>1</Active>\n\
         <Manual>0</Manual>\n\
         <Type>1</Type>\n\
         <IsNull>0</IsNull>\n\
         <OutlineNumber>0</OutlineNumber>\n\
         <OutlineLevel>0</OutlineLevel>\n\
         <Start>{start}T08:00:00</Start>\n\
         <Finish>{finish}T17:00:00</Finish>\n\
         <Duration>PT{}H0M0S</Duration>\n\
         <DurationFormat>7</DurationFormat>\n\
         <Milestone>0</Milestone>\n\
         <Summary>1</Summary>\n\
         <CalendarUID>-1</CalendarUID>\n\
         </Task>\n",
        plan.workdays * (DAY_MINUTES / 60),
    );

    // Track hierarchical OutlineNumber counters ("1", "1.1", "1.1.1", ...).
    let mut counters: Vec<usize> = Vec::with_capacity(8);
    let mut outline_number = String::with_capacity(24);

    for (at, item) in items.iter().enumerate() {
        let number = at + 1;
        let level = levels[at];
        let summary = has_children[at];
        let task = plan.tasks.get(at).and_then(Option::as_ref);
        let settings = data.tasks.get(&item.id);

        if counters.len() < level {
            counters.resize(level, 0);
        } else {
            counters.truncate(level);
        }
        counters[level - 1] += 1;
        outline_number.clear();
        for (idx, count) in counters.iter().enumerate() {
            if idx > 0 {
                outline_number.push('.');
            }
            let _ = write!(outline_number, "{count}");
        }

        let (task_start, task_finish, days, critical) = match task {
            Some(t) => (t.start, t.finish, t.days, t.critical && !summary),
            None => (start, start, 0, false),
        };
        let milestone = !summary && days == 0;
        let finish_time = if milestone { "08:00:00" } else { "17:00:00" };
        let wbs = display_code(&item.code);

        // Strict mspdi_pj14.xsd <Task> element sequence:
        // UID, ID, Name, Active, Manual, Type, IsNull, WBS, OutlineNumber, OutlineLevel,
        // Start, Finish, Duration, DurationFormat, EffortDriven, Milestone, Summary, Critical,
        // PercentComplete, ActualDuration, RemainingDuration, ConstraintType, ConstraintDate,
        // CalendarUID, PredecessorLink.
        // Type=1 (Fixed Duration) + EffortDriven=0 guarantees MS Project preserves Metra's
        // exact task duration in days even when resources/assignments are attached.
        let total_hours = days * (DAY_MINUTES / 60);
        let _ = write!(xml, "<Task>\n<UID>{number}</UID>\n<ID>{number}</ID>\n<Name>");
        push_escaped(&mut xml, &item.item);
        xml.push_str("</Name>\n<Active>1</Active>\n<Manual>0</Manual>\n<Type>1</Type>\n<IsNull>0</IsNull>\n<WBS>");
        push_escaped(&mut xml, &wbs);
        let _ = write!(
            xml,
            "</WBS>\n\
             <OutlineNumber>{outline_number}</OutlineNumber>\n\
             <OutlineLevel>{level}</OutlineLevel>\n\
             <Start>{task_start}T08:00:00</Start>\n\
             <Finish>{task_finish}T{finish_time}</Finish>\n\
             <Duration>PT{total_hours}H0M0S</Duration>\n\
             <DurationFormat>7</DurationFormat>\n\
             <EffortDriven>0</EffortDriven>\n\
             <Milestone>{}</Milestone>\n\
             <Summary>{}</Summary>\n\
             <Critical>{}</Critical>\n",
            u8::from(milestone),
            u8::from(summary),
            u8::from(critical),
        );

        if !summary {
            let progress = settings.map_or(0., |s| s.progress).clamp(0., 100.).round() as u32;
            let total_mins = u64::from(days) * u64::from(DAY_MINUTES);
            let actual_mins = (total_mins * u64::from(progress) + 50) / 100;
            let rem_mins = total_mins.saturating_sub(actual_mins);
            let _ = writeln!(
                xml,
                "<PercentComplete>{progress}</PercentComplete>\n\
                 <ActualDuration>PT{}H{}M0S</ActualDuration>\n\
                 <RemainingDuration>PT{}H{}M0S</RemainingDuration>",
                actual_mins / 60,
                actual_mins % 60,
                rem_mins / 60,
                rem_mins % 60,
            );
            // Predecessor-driven tasks stay ASAP (0) so MS Project never pops up a scheduling
            // conflict; free-standing tasks starting after project start keep SNET (4) on their
            // scheduled working day.
            if valid_links[at].is_empty() && task_start > start {
                let _ = writeln!(xml, "<ConstraintType>4</ConstraintType>\n<ConstraintDate>{task_start}T08:00:00</ConstraintDate>");
            } else {
                xml.push_str("<ConstraintType>0</ConstraintType>\n");
            }
        }
        xml.push_str("<CalendarUID>-1</CalendarUID>\n");

        if !summary {
            for &(from_idx, kind, lag, calendar) in &valid_links[at] {
                let from_uid = from_idx + 1;
                // MSPDI link types: 0 FF, 1 FS, 2 SF, 3 SS.
                // Lag is in tenths of a minute: format 7 = working days, 8 = elapsed calendar days.
                let kind_code = match kind {
                    LinkKind::FinishFinish => 0,
                    LinkKind::FinishStart => 1,
                    LinkKind::StartFinish => 2,
                    LinkKind::StartStart => 3,
                };
                // Avoid negative lag that would push a task before project start (MS Project conflict).
                let safe_lag = if lag < 0 {
                    let pred_anchor = plan.tasks.get(from_idx).and_then(Option::as_ref).map_or(0, |t| match kind {
                        LinkKind::FinishStart | LinkKind::FinishFinish => t.ef,
                        LinkKind::StartStart | LinkKind::StartFinish => t.es,
                    });
                    lag.max(-(pred_anchor as i32))
                } else {
                    lag
                };
                let (msp_lag, format) = if calendar { (i64::from(safe_lag) * 24 * 60 * 10, 8) } else { (i64::from(safe_lag) * i64::from(DAY_MINUTES) * 10, 7) };
                let _ = writeln!(
                    xml,
                    "<PredecessorLink><PredecessorUID>{from_uid}</PredecessorUID><Type>{kind_code}</Type><CrossProject>0</CrossProject><LinkLag>{msp_lag}</LinkLag><LagFormat>{format}</LagFormat></PredecessorLink>"
                );
            }
        }
        xml.push_str("</Task>\n");
    }

    xml.push_str("</Tasks>\n");
    match snapshot {
        Some(snapshot) => write_resources_and_assignments(&mut xml, snapshot, &has_children, plan, start),
        None => xml.push_str("<Resources/>\n<Assignments/>\n"),
    }
    xml.push_str("</Project>\n");
    xml
}

/// Emits `<Resources>` and `<Assignments>` in strict `mspdi_pj14.xsd` order from the budget's
/// ACUs (including nested subpartidas), matching `item_input_costs` so totals equal costo directo.
fn write_resources_and_assignments(xml: &mut String, snapshot: &IndexedSnapshot, has_children: &[bool], plan: &Plan, project_start: crate::calendario::Date) {
    // Aggregate cost per (item_index, input_index) so an input appearing both directly and via a
    // subpartida produces a single clean assignment per (task, resource).
    let mut per_task: FxHashMap<(usize, usize), f64> = FxHashMap::default();
    let mut used = vec![false; snapshot.inputs.len()];
    item_input_costs(snapshot, |at, input_id, cost| {
        if cost <= 0. || has_children.get(at).copied().unwrap_or(true) {
            return;
        }
        let Some(pos) = snapshot.input_at(input_id) else { return };
        used[pos] = true;
        *per_task.entry((at, pos)).or_default() += cost;
    });

    // Order resources by ACU group (labor, materials, equipment, subcontracts), then by name.
    let mut order: Vec<usize> = (0..snapshot.inputs.len()).filter(|&i| used[i]).collect();
    order.sort_by(|&a, &b| {
        let ia = &snapshot.inputs[a];
        let ib = &snapshot.inputs[b];
        type_rank(&ia.type_id).cmp(&type_rank(&ib.type_id)).then_with(|| ia.name.cmp(&ib.name))
    });

    if order.is_empty() {
        xml.push_str("<Resources/>\n<Assignments/>\n");
        return;
    }

    let mut res_uid = vec![0usize; snapshot.inputs.len()];
    xml.push_str("<Resources>\n");
    for (idx, &pos) in order.iter().enumerate() {
        let uid = idx + 1;
        res_uid[pos] = uid;
        let input = &snapshot.inputs[pos];
        let price = input.price.get();
        let percent_labor = is_percent_of_labor(&input.unit_name);
        let is_work = InputType::uses_crew(&input.type_id) && price > 0. && !percent_labor;
        let group = match input.type_id.key_str() {
            "labor" => "MANO DE OBRA",
            "material" => "MATERIALES",
            "equipment" => "EQUIPOS",
            _ => "SUBCONTRATOS",
        };
        let (res_type, rate, rate_fmt) = if is_work {
            (1u8, price, 2u8) // Work: StandardRate per hour
        } else if price > 0. && !percent_labor {
            (0u8, price, 8u8) // Material: StandardRate per unit
        } else {
            (0u8, 1.0, 8u8) // %mo or unpriced: 1 S/ per unit so Units = cost
        };

        // Strict mspdi_pj14.xsd <Resource> sequence:
        // UID, ID, Name, Type, IsNull, MaterialLabel, Group, MaxUnits, AccrueAt,
        // StandardRate, StandardRateFormat, CostPerUse, CalendarUID.
        let _ = write!(xml, "<Resource>\n<UID>{uid}</UID>\n<ID>{uid}</ID>\n<Name>");
        push_escaped(xml, &input.name);
        let _ = writeln!(xml, "</Name>\n<Type>{res_type}</Type>\n<IsNull>0</IsNull>");
        if !is_work {
            let raw_label = if price > 0. && !percent_labor && !input.unit_name.is_empty() { input.unit_name.as_str() } else { "S/." };
            let label = sanitize_material_label(raw_label);
            if !label.is_empty() {
                xml.push_str("<MaterialLabel>");
                push_escaped(xml, &label);
                xml.push_str("</MaterialLabel>\n");
            }
        }
        let _ = writeln!(xml, "<Group>{group}</Group>");
        if is_work {
            xml.push_str("<MaxUnits>1.00</MaxUnits>\n");
        }
        let _ = writeln!(xml, "<AccrueAt>3</AccrueAt>\n<StandardRate>{rate:.4}</StandardRate>\n<StandardRateFormat>{rate_fmt}</StandardRateFormat>\n<CostPerUse>0</CostPerUse>");
        if is_work {
            xml.push_str("<CalendarUID>1</CalendarUID>\n");
        }
        xml.push_str("</Resource>\n");
    }
    xml.push_str("</Resources>\n");

    // Emit assignments sorted by (task_uid, resource_uid) for deterministic output.
    let mut entries: Vec<(usize, usize, f64)> = per_task.into_iter().filter(|&(_, cost)| cost > 0.).map(|((at, pos), cost)| (at, pos, cost)).collect();
    entries.sort_unstable_by_key(|&(at, pos, _)| (at, res_uid[pos]));

    xml.push_str("<Assignments>\n");
    for (idx, (at, pos, cost)) in entries.into_iter().enumerate() {
        let a_uid = idx + 1;
        let t_uid = at + 1;
        let r_uid = res_uid[pos];
        let input = &snapshot.inputs[pos];
        let price = input.price.get();
        let percent_labor = is_percent_of_labor(&input.unit_name);
        let is_work = InputType::uses_crew(&input.type_id) && price > 0. && !percent_labor;
        let (task_start, task_finish, days) = match plan.tasks.get(at).and_then(Option::as_ref) {
            Some(t) => (t.start, t.finish, t.days),
            None => (project_start, project_start, 0),
        };
        let finish_time = if days == 0 { "08:00:00" } else { "17:00:00" };

        // Strict mspdi_pj14.xsd <Assignment> sequence:
        // UID, TaskUID, ResourceUID, Cost, Finish, Start, Units, Work.
        let _ = writeln!(
            xml,
            "<Assignment>\n<UID>{a_uid}</UID>\n<TaskUID>{t_uid}</TaskUID>\n<ResourceUID>{r_uid}</ResourceUID>\n<Cost>{cost:.2}</Cost>\n<Finish>{task_finish}T{finish_time}</Finish>\n<Start>{task_start}T08:00:00</Start>"
        );
        if is_work {
            let hours = cost / price;
            let total_secs = (hours * 3600.0).round() as u64;
            let h = total_secs / 3600;
            let m = (total_secs % 3600) / 60;
            let s = total_secs % 60;
            let task_hours = f64::from(days.max(1)) * f64::from(DAY_MINUTES / 60);
            let units = (hours / task_hours).max(0.0001);
            let _ = writeln!(xml, "<Units>{units:.4}</Units>\n<Work>PT{h}H{m}M{s}S</Work>");
        } else {
            let units = if price > 0. && !percent_labor { cost / price } else { cost };
            let _ = writeln!(xml, "<Units>{units:.4}</Units>");
        }
        xml.push_str("</Assignment>\n");
    }
    xml.push_str("</Assignments>\n");
}

/// The project's base calendar: working days of the week (08:00–12:00, 13:00–17:00) in
/// `<WeekDays>` and holidays in `<Exceptions>` (standard MSPDI 2007–2024 format).
fn calendar(xml: &mut String, data: &ScheduleData) {
    xml.push_str("<Calendars>\n<Calendar>\n<UID>1</UID>\n<Name>Metra</Name>\n<IsBaseCalendar>1</IsBaseCalendar>\n<BaseCalendarUID>-1</BaseCalendarUID>\n<WeekDays>\n");
    // MS Project DayType: 1 = Sunday, 2 = Monday .. 7 = Saturday; Metra's week starts on Monday (0).
    for day_type in 1..=7u32 {
        let weekday = (day_type + 5) % 7;
        if data.calendar.works_on(weekday) {
            let _ = writeln!(
                xml,
                "<WeekDay><DayType>{day_type}</DayType><DayWorking>1</DayWorking><WorkingTimes><WorkingTime><FromTime>08:00:00</FromTime><ToTime>12:00:00</ToTime></WorkingTime><WorkingTime><FromTime>13:00:00</FromTime><ToTime>17:00:00</ToTime></WorkingTime></WorkingTimes></WeekDay>"
            );
        } else {
            let _ = writeln!(xml, "<WeekDay><DayType>{day_type}</DayType><DayWorking>0</DayWorking></WeekDay>");
        }
    }
    xml.push_str("</WeekDays>\n");
    let holidays = data.calendar.holidays();
    if !holidays.is_empty() {
        xml.push_str("<Exceptions>\n");
        for holiday in holidays {
            let _ = writeln!(
                xml,
                "<Exception><EnteredByOccurrences>0</EnteredByOccurrences><TimePeriod><FromDate>{holiday}T00:00:00</FromDate><ToDate>{holiday}T23:59:00</ToDate></TimePeriod><Occurrences>1</Occurrences><Name>Feriado</Name><Type>1</Type><DayWorking>0</DayWorking></Exception>"
            );
        }
        xml.push_str("</Exceptions>\n");
    }
    xml.push_str("</Calendar>\n</Calendars>\n");
}

/// Result of importing a Microsoft Project XML file back into an existing Metra budget:
/// updates only schedule fields (days, start date and predecessors) on matching partidas,
/// Filters task predecessors to valid, deduplicated, cycle-free edges (`from_idx -> to_idx`)
/// so MS Project never encounters circular dependencies or invalid summary links on import.
fn acyclic_links(items: &[BudgetItem], data: &ScheduleData, uid_map: &FxHashMap<&RecordId, (usize, bool)>, has_children: &[bool], check_cycles: bool) -> Vec<Vec<(usize, LinkKind, i32, bool)>> {
    let n = items.len();
    let mut result: Vec<Vec<(usize, LinkKind, i32, bool)>> = vec![Vec::new(); n];
    // Fast O(E) path when the CPM plan is already verified cycle-free (`plan.cycle.is_none()`).
    if !check_cycles {
        for (to, item) in items.iter().enumerate() {
            if has_children[to] {
                continue;
            }
            let Some(settings) = data.tasks.get(&item.id) else { continue };
            for link in &settings.links {
                let Some(&(from, from_is_summary)) = uid_map.get(&link.from) else { continue };
                if from == to || from_is_summary || result[to].iter().any(|&(f, ..)| f == from) {
                    continue;
                }
                result[to].push((from, link.kind, link.lag, link.calendar));
            }
        }
        return result;
    }
    // Adjacency list `succ[u]` = accepted successors of `u`, used for cycle checks.
    let mut succ: Vec<Vec<usize>> = vec![Vec::new(); n];
    let mut stack: Vec<usize> = Vec::new();
    let mut seen: Vec<u32> = vec![0; n];
    let mut stamp: u32 = 0;

    for (to, item) in items.iter().enumerate() {
        if has_children[to] {
            continue;
        }
        let Some(settings) = data.tasks.get(&item.id) else { continue };
        for link in &settings.links {
            let Some(&(from, from_is_summary)) = uid_map.get(&link.from) else { continue };
            if from == to || from_is_summary || result[to].iter().any(|&(f, ..)| f == from) {
                continue;
            }
            // Adding `from -> to` creates a cycle iff `from` is already reachable from `to`.
            stamp = stamp.wrapping_add(1);
            if stamp == 0 {
                seen.fill(0);
                stamp = 1;
            }
            stack.clear();
            stack.push(to);
            seen[to] = stamp;
            let mut cyclic = false;
            while let Some(u) = stack.pop() {
                for &v in &succ[u] {
                    if v == from {
                        cyclic = true;
                        break;
                    }
                    if seen[v] != stamp {
                        seen[v] = stamp;
                        stack.push(v);
                    }
                }
                if cyclic {
                    break;
                }
            }
            if !cyclic {
                succ[from].push(to);
                result[to].push((from, link.kind, link.lag, link.calendar));
            }
        }
    }
    result
}

/// Sanitizes a `<MaterialLabel>` to satisfy MS Project's strict validation rules:
/// - no brackets (`[`, `]`), list separators (`,`, `;`) or control characters,
/// - must not match any MS Project duration/time unit in Spanish or English (e.g. `m`, `hr`,
///   `día`, `sem`, `mes`, `a`, `d`, `w`, `mo`, `y` — append `.` as MS Project recommends),
/// - at most 32 characters.
pub(super) fn sanitize_material_label(raw: &str) -> String {
    let cleaned: String = raw
        .trim()
        .chars()
        .filter(|&c| !matches!(c, '[' | ']' | ',' | ';') && !c.is_control())
        .take(31)
        .collect();
    let trimmed = cleaned.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let lower = trimmed.to_lowercase();
    let is_time_unit = matches!(
        lower.as_str(),
        "m" | "min" | "mins" | "minute" | "minutes" | "minuto" | "minutos" | "em" | "emin" | "emins"
            | "h" | "hr" | "hrs" | "hour" | "hours" | "hora" | "horas" | "eh" | "ehr" | "ehrs"
            | "d" | "dy" | "dys" | "day" | "days" | "dia" | "dias" | "día" | "días" | "ed" | "edy" | "eday" | "edays" | "edia" | "edía"
            | "w" | "wk" | "wks" | "week" | "weeks" | "s" | "sem" | "sems" | "semana" | "semanas" | "ew" | "ewk" | "ewks" | "esem"
            | "mo" | "mos" | "mon" | "mons" | "month" | "months" | "mes" | "meses" | "emo" | "emon" | "emes"
            | "y" | "yr" | "yrs" | "year" | "years" | "a" | "año" | "años" | "ano" | "anos" | "ey" | "eyr" | "ea"
    );
    if is_time_unit { format!("{trimmed}.") } else { trimmed.to_owned() }
}

/// Writes XML 1.0 escaped character data directly into `out`, copying clean runs as whole slices.
fn push_escaped(out: &mut String, text: &str) {
    let mut last = 0;
    for (i, c) in text.char_indices() {
        let escaped = match c {
            '&' => "&amp;",
            '<' => "&lt;",
            '>' => "&gt;",
            '"' => "&quot;",
            '\'' => "&apos;",
            // Control characters other than tab/LF/CR are forbidden in XML 1.0.
            c if c.is_control() && !matches!(c, '\t' | '\n' | '\r') => "",
            _ => continue,
        };
        if i > last {
            out.push_str(&text[last..i]);
        }
        out.push_str(escaped);
        last = i + c.len_utf8();
    }
    if last < text.len() {
        out.push_str(&text[last..]);
    }
}
