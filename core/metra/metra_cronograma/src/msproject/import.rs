//! MSPDI XML import: matches tasks by Text1/WBS/name, parses ISO durations/lags, and drops cycles.

use metra_comun::RecordId;
use rustc_hash::FxHashMap;

use super::DAY_MINUTES;
use crate::calendario::Date;
use crate::dependencias::{Link, LinkKind, MAX_LAG};
use crate::modelo::ScheduleData;
use crate::ruta_critica::Plan;
use crate::tareas::{MAX_DAYS, TaskSettings, duration};
use metra_datos::BudgetItem;
use metra_datos::format::display_code;

#[derive(Clone, Debug, Default)]
pub struct ProjectImport {
    /// Partidas whose schedule changed, ready for `ScheduleStore::save_tasks`.
    pub tasks: Vec<(RecordId, TaskSettings)>,
    /// Leaf tasks in the XML matched to a Metra partida.
    pub matched: usize,
    /// Leaf tasks in the XML that had no matching partida in this budget.
    pub unmatched: usize,
    /// Predecessor links skipped (unknown/summary target, duplicate or cycle).
    pub dropped_links: usize,
    /// Project `<StartDate>` found in the XML, if any.
    pub project_start: Option<Date>,
}

/// Imports task durations, start dates and predecessors from an MS Project XML (MSPDI) string
/// into the existing `items` of the budget. Never adds/removes partidas or touches resources.
pub fn import_project_xml(xml: &str, items: &[BudgetItem], data: &ScheduleData, plan: &Plan) -> Result<ProjectImport, String> {
    let tasks_block = xml_between(xml, "<Tasks>", "</Tasks>").ok_or_else(|| "El archivo XML no contiene una sección <Tasks> de MS Project.".to_owned())?;
    let header = xml.split("<Tasks>").next().unwrap_or("");
    let project_start = xml_tag(header, "StartDate").and_then(parse_xml_date);
    let minutes_per_day = xml_tag(header, "MinutesPerDay").and_then(|s| s.trim().parse::<u32>().ok()).filter(|&m| m > 0).unwrap_or(DAY_MINUTES);
    let base_start = data.start.unwrap_or(plan.start);

    // Index Metra leaf partidas by normalized code ("01.02.03" -> "1.2.3") and unique normalized name.
    let mut by_code: FxHashMap<String, usize> = FxHashMap::default();
    let mut by_name: FxHashMap<String, Option<usize>> = FxHashMap::default();
    for (at, item) in items.iter().enumerate() {
        if item.is_title() {
            continue;
        }
        by_code.insert(normalize_code(&display_code(&item.code)), at);
        let key = normalize_name(&item.item);
        by_name.entry(key).and_modify(|slot| *slot = None).or_insert(Some(at));
    }

    // Pass 1: parse every non-summary, non-root <Task> from <Tasks>.
    struct ParsedTask {
        uid: u32,
        item_at: Option<usize>,
        days: u32,
        start: Option<Date>,
        links: Vec<(u32, LinkKind, i32, bool)>,
    }

    let mut parsed: Vec<ParsedTask> = Vec::new();
    let mut uid_to_item: FxHashMap<u32, usize> = FxHashMap::default();
    let mut matched = 0usize;
    let mut unmatched = 0usize;

    let mut cursor = tasks_block;
    let mut matched_items = vec![false; items.len()];
    while let Some(task_xml) = next_xml_block(&mut cursor, "<Task>", "</Task>") {
        let uid = match xml_tag(task_xml, "UID").and_then(|s| s.trim().parse::<u32>().ok()) {
            Some(uid) if uid > 0 => uid,
            _ => continue,
        };
        if xml_tag(task_xml, "Summary").is_some_and(|s| s.trim() == "1") {
            continue;
        }
        let wbs = xml_tag(task_xml, "WBS").map(unescape_xml).unwrap_or_default();
        let ext_code = find_extended_text1(task_xml);
        let name = xml_tag(task_xml, "Name").map(unescape_xml).unwrap_or_default();

        let item_at = ext_code
            .as_deref()
            .and_then(|c| by_code.get(&normalize_code(c)).copied())
            .or_else(|| by_code.get(&normalize_code(&wbs)).copied())
            .or_else(|| by_name.get(&normalize_name(&name)).copied().flatten())
            .filter(|&at| !matched_items[at]);

        if let Some(at) = item_at {
            matched_items[at] = true;
            uid_to_item.insert(uid, at);
            matched += 1;
        } else {
            unmatched += 1;
        }

        let milestone = xml_tag(task_xml, "Milestone").is_some_and(|s| s.trim() == "1");
        let days = if milestone {
            0
        } else {
            xml_tag(task_xml, "Duration").and_then(|d| parse_iso_duration_days(d, minutes_per_day)).unwrap_or(1).min(MAX_DAYS)
        };
        let start = xml_tag(task_xml, "Start").and_then(parse_xml_date);

        let mut links = Vec::new();
        let mut lcur = task_xml;
        while let Some(link_xml) = next_xml_block(&mut lcur, "<PredecessorLink>", "</PredecessorLink>") {
            let Some(pred_uid) = xml_tag(link_xml, "PredecessorUID").and_then(|s| s.trim().parse::<u32>().ok()) else { continue };
            let kind = match xml_tag(link_xml, "Type").and_then(|s| s.trim().parse::<u8>().ok()).unwrap_or(1) {
                0 => LinkKind::FinishFinish,
                2 => LinkKind::StartFinish,
                3 => LinkKind::StartStart,
                _ => LinkKind::FinishStart,
            };
            let raw_lag = xml_tag(link_xml, "LinkLag").and_then(|s| s.trim().parse::<i64>().ok()).unwrap_or(0);
            let lag_fmt = xml_tag(link_xml, "LagFormat").and_then(|s| s.trim().parse::<u8>().ok()).unwrap_or(7);
            let (lag, calendar) = parse_msp_lag(raw_lag, lag_fmt, minutes_per_day);
            links.push((pred_uid, kind, lag.clamp(-MAX_LAG, MAX_LAG), calendar));
        }

        parsed.push(ParsedTask { uid, item_at, days, start, links });
    }

    // Pass 2: resolve predecessors to RecordIds with cycle protection and build TaskSettings.
    let n = items.len();
    let mut succ: Vec<Vec<usize>> = vec![Vec::new(); n];
    let mut stack: Vec<usize> = Vec::new();
    let mut seen: Vec<u32> = vec![0; n];
    let mut stamp: u32 = 0;
    let mut dropped_links = 0usize;
    let mut tasks = Vec::new();

    for task in parsed {
        let Some(to) = task.item_at else { continue };
        let item = &items[to];
        let mut resolved: Vec<Link> = Vec::new();
        for (pred_uid, kind, lag, calendar) in task.links {
            if pred_uid == task.uid {
                dropped_links += 1;
                continue;
            }
            let Some(&from) = uid_to_item.get(&pred_uid) else {
                dropped_links += 1;
                continue;
            };
            if from == to || resolved.iter().any(|l| l.from == items[from].id) {
                dropped_links += 1;
                continue;
            }
            // Cycle check: adding `from -> to` creates a cycle iff `from` is reachable from `to`.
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
            if cyclic {
                dropped_links += 1;
                continue;
            }
            succ[from].push(to);
            resolved.push(Link { from: items[from].id.clone(), kind, lag, calendar });
        }

        let current = data.tasks.get(&item.id).cloned().unwrap_or_default();
        // Keep days=None when it already matches the budget's yield duration so Metra stays dynamic.
        let (yield_days, _) = duration(item, Some(&TaskSettings { days: None, crews: current.crews, ..Default::default() }));
        let next_days = (task.days != yield_days).then_some(task.days);
        let next_start = if resolved.is_empty() { task.start.filter(|&d| d > base_start) } else { None };
        let next = TaskSettings { days: next_days, crews: current.crews, links: resolved, start: next_start, progress: current.progress };
        if next != current {
            tasks.push((item.id.clone(), next));
        }
    }

    Ok(ProjectImport { tasks, matched, unmatched, dropped_links, project_start })
}

fn xml_between<'a>(haystack: &'a str, open: &str, close: &str) -> Option<&'a str> {
    let start = haystack.find(open)? + open.len();
    let end = haystack[start..].find(close)? + start;
    Some(&haystack[start..end])
}

fn next_xml_block<'a>(cursor: &mut &'a str, open: &str, close: &str) -> Option<&'a str> {
    let start = cursor.find(open)? + open.len();
    let rest = &cursor[start..];
    let end = rest.find(close)?;
    *cursor = &rest[end + close.len()..];
    Some(&rest[..end])
}

/// Extracts the inner text of `<tag>...</tag>` without heap allocations.
fn xml_tag<'a>(block: &'a str, tag: &str) -> Option<&'a str> {
    let mut open_buf = [0u8; 64];
    let mut close_buf = [0u8; 64];
    let (open_len, close_len) = (tag.len() + 2, tag.len() + 3);
    if close_len <= close_buf.len() {
        open_buf[0] = b'<';
        open_buf[1..1 + tag.len()].copy_from_slice(tag.as_bytes());
        open_buf[1 + tag.len()] = b'>';
        close_buf[0] = b'<';
        close_buf[1] = b'/';
        close_buf[2..2 + tag.len()].copy_from_slice(tag.as_bytes());
        close_buf[2 + tag.len()] = b'>';
        // SAFETY: `tag` is valid UTF-8 and `<`, `/`, `>` are ASCII.
        let open = std::str::from_utf8(&open_buf[..open_len]).ok()?;
        let close = std::str::from_utf8(&close_buf[..close_len]).ok()?;
        let start = block.find(open)? + open.len();
        let end = block[start..].find(close)? + start;
        return Some(&block[start..end]);
    }
    let open = format!("<{tag}>");
    let start = block.find(&open)? + open.len();
    let close = format!("</{tag}>");
    let end = block[start..].find(&close)? + start;
    Some(&block[start..end])
}

/// Reads S10/Delphin item code stored in MS Project Text1 (`FieldID` 188743731), if present.
fn find_extended_text1(task_xml: &str) -> Option<String> {
    let mut cur = task_xml;
    while let Some(ext) = next_xml_block(&mut cur, "<ExtendedAttribute>", "</ExtendedAttribute>") {
        if xml_tag(ext, "FieldID").is_some_and(|id| id.trim() == "188743731") {
            return xml_tag(ext, "Value").map(unescape_xml);
        }
    }
    None
}

fn parse_xml_date(text: &str) -> Option<Date> {
    Date::parse(text.trim().get(..10)?)
}

/// Parses ISO 8601 duration (`PT16H0M0S`, `P2DT4H0M0S`, `PT8H30M0S`) into working days.
fn parse_iso_duration_days(text: &str, minutes_per_day: u32) -> Option<u32> {
    let s = text.trim();
    if !s.starts_with('P') {
        return None;
    }
    let mut days = 0.0_f64;
    let mut hours = 0.0_f64;
    let mut mins = 0.0_f64;
    let mut secs = 0.0_f64;
    let mut in_time = false;
    let mut num = String::new();
    for ch in s[1..].chars() {
        match ch {
            'T' => in_time = true,
            '0'..='9' | '.' => num.push(ch),
            'D' if !in_time => {
                days = num.parse().unwrap_or(0.0);
                num.clear();
            }
            'H' if in_time => {
                hours = num.parse().unwrap_or(0.0);
                num.clear();
            }
            'M' if in_time => {
                mins = num.parse().unwrap_or(0.0);
                num.clear();
            }
            'S' if in_time => {
                secs = num.parse().unwrap_or(0.0);
                num.clear();
            }
            _ => num.clear(),
        }
    }
    let total_minutes = days * f64::from(minutes_per_day) + hours * 60.0 + mins + secs / 60.0;
    if total_minutes <= 1e-6 {
        return Some(0);
    }
    Some((total_minutes / f64::from(minutes_per_day)).round().max(1.0) as u32)
}

/// Converts MSPDI `LinkLag` (tenths of a minute) and `LagFormat` to Metra `(days, calendar)`.
fn parse_msp_lag(raw_lag: i64, lag_fmt: u8, minutes_per_day: u32) -> (i32, bool) {
    if raw_lag == 0 {
        return (0, false);
    }
    let calendar = matches!(lag_fmt, 4 | 6 | 8 | 10 | 12 | 20);
    let divisor = if calendar { 24.0 * 60.0 * 10.0 } else { f64::from(minutes_per_day) * 10.0 };
    let days = (raw_lag as f64 / divisor).round() as i32;
    (days, calendar)
}

/// Normalizes WBS / item codes so `"01.02.03"` and `"1.2.3"` match identically.
fn normalize_code(code: &str) -> String {
    code.trim()
        .split('.')
        .filter(|seg| !seg.is_empty())
        .map(|seg| seg.trim().trim_start_matches('0'))
        .map(|seg| if seg.is_empty() { "0" } else { seg })
        .collect::<Vec<_>>()
        .join(".")
}

fn normalize_name(name: &str) -> String {
    name.split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase()
}

fn unescape_xml(text: &str) -> String {
    if !text.contains('&') {
        return text.to_owned();
    }
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(amp) = rest.find('&') {
        out.push_str(&rest[..amp]);
        rest = &rest[amp + 1..];
        if let Some(semi) = rest.find(';') {
            let entity = &rest[..semi];
            match entity {
                "amp" => out.push('&'),
                "lt" => out.push('<'),
                "gt" => out.push('>'),
                "quot" => out.push('"'),
                "apos" => out.push('\''),
                e if e.starts_with("#x") || e.starts_with("#X") => {
                    if let Some(ch) = u32::from_str_radix(&e[2..], 16).ok().and_then(char::from_u32) {
                        out.push(ch);
                    }
                }
                e if e.starts_with('#') => {
                    if let Some(ch) = e[1..].parse::<u32>().ok().and_then(char::from_u32) {
                        out.push(ch);
                    }
                }
                _ => {
                    out.push('&');
                    out.push_str(entity);
                    out.push(';');
                }
            }
            rest = &rest[semi + 1..];
        } else {
            out.push('&');
        }
    }
    out.push_str(rest);
    out
}
