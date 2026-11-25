//! The schedule for Microsoft Project: an XML file in Project's own exchange format (MSPDI),
//! which Project (and ProjectLibre, GanttProject) opens as a project. Every row of the budget
//! is a task, titles as summary tasks by their depth; partidas carry their days (8-hour days),
//! dates, predecesoras with their kind and lag, «no comenzar antes de» and avance. The working
//! days of the week and the holidays go as the project's calendar, so Project draws the Gantt
//! and the PERT/CPM network as Metra planned them.

use std::fmt::Write;

use metra_comun::RecordId;
use rustc_hash::FxHashMap;

use super::dependencias::LinkKind;
use super::modelo::ScheduleData;
use super::ruta_critica::Plan;
use metra_presupuesto::BudgetItem;
use metra_presupuesto::format::display_code;

/// Minutes of work in a day (8 h).
const DAY_MINUTES: u32 = 8 * 60;

/// The project as MSPDI XML.
pub fn project_xml(name: &str, items: &[BudgetItem], data: &ScheduleData, plan: &Plan) -> String {
    let mut xml = String::with_capacity(512 + items.len() * 600);
    let start = plan.start;
    let _ = write!(
        xml,
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<Project xmlns=\"http://schemas.microsoft.com/project\">\n<SaveVersion>14</SaveVersion>\n<Name>{0}</Name>\n<Title>{0}</Title>\n<ScheduleFromStart>1</ScheduleFromStart>\n<StartDate>{start}T08:00:00</StartDate>\n<FinishDate>{1}T17:00:00</FinishDate>\n<CalendarUID>1</CalendarUID>\n<DefaultStartTime>08:00:00</DefaultStartTime>\n<DefaultFinishTime>17:00:00</DefaultFinishTime>\n<MinutesPerDay>{DAY_MINUTES}</MinutesPerDay>\n<MinutesPerWeek>{2}</MinutesPerWeek>\n<DaysPerMonth>20</DaysPerMonth>\n<DurationFormat>7</DurationFormat>\n<WorkFormat>2</WorkFormat>\n",
        escape(name),
        plan.finish,
        DAY_MINUTES * data.calendar.week().count_ones(),
    );
    calendar(&mut xml, data);
    // Each row's task number, in order (1 is the first; 0 is the project's own summary).
    let uid: FxHashMap<&RecordId, usize> = items.iter().enumerate().map(|(at, item)| (&item.id, at + 1)).collect();
    xml.push_str("<Tasks>\n<Task><UID>0</UID><ID>0</ID>");
    let _ = writeln!(xml, "<Name>{}</Name><Type>1</Type><IsNull>0</IsNull><OutlineNumber>0</OutlineNumber><OutlineLevel>0</OutlineLevel><Summary>1</Summary></Task>", escape(name));
    for (at, item) in items.iter().enumerate() {
        let Some(task) = plan.tasks.get(at).and_then(Option::as_ref) else { continue };
        let number = at + 1;
        let settings = data.tasks.get(&item.id);
        let summary = item.is_title();
        let milestone = !summary && task.days == 0;
        let _ = write!(
            xml,
            "<Task><UID>{number}</UID><ID>{number}</ID><Name>{}</Name><Type>{}</Type><IsNull>0</IsNull><WBS>{code}</WBS><OutlineNumber>{code}</OutlineNumber><OutlineLevel>{}</OutlineLevel>",
            escape(&item.item),
            if summary { 1 } else { 0 },
            item.depth(),
            code = display_code(&item.code),
        );
        let finish_time = if milestone { "08:00:00" } else { "17:00:00" };
        let _ = write!(
            xml,
            "<Start>{}T08:00:00</Start><Finish>{}T{finish_time}</Finish><Duration>PT{}H0M0S</Duration><DurationFormat>7</DurationFormat><Summary>{}</Summary><Milestone>{}</Milestone><Critical>{}</Critical><Manual>0</Manual><CalendarUID>-1</CalendarUID>",
            task.start,
            task.finish,
            task.days * DAY_MINUTES / 60,
            u8::from(summary),
            u8::from(milestone),
            u8::from(task.critical && !summary),
        );
        if !summary {
            let progress = settings.map_or(0., |settings| settings.progress).round() as u32;
            let _ = write!(xml, "<PercentComplete>{progress}</PercentComplete>");
            match settings.and_then(|settings| settings.start) {
                Some(date) => {
                    let _ = write!(xml, "<ConstraintType>4</ConstraintType><ConstraintDate>{date}T08:00:00</ConstraintDate>");
                }
                None => xml.push_str("<ConstraintType>0</ConstraintType>"),
            }
            for link in settings.map_or(&[][..], |settings| settings.links.as_slice()) {
                let Some(from) = uid.get(&link.from) else { continue };
                // Project's kinds: 0 FF, 1 FS, 2 SF, 3 SS; the lag in tenths of a minute, of working
                // days (format 7) or of whole calendar days (8, «edays»).
                let kind = match link.kind {
                    LinkKind::FinishFinish => 0,
                    LinkKind::FinishStart => 1,
                    LinkKind::StartFinish => 2,
                    LinkKind::StartStart => 3,
                };
                let (lag, format) = if link.calendar { (i64::from(link.lag) * 24 * 60 * 10, 8) } else { (i64::from(link.lag) * i64::from(DAY_MINUTES) * 10, 7) };
                let _ = write!(
                    xml,
                    "<PredecessorLink><PredecessorUID>{from}</PredecessorUID><Type>{kind}</Type><CrossProject>0</CrossProject><LinkLag>{lag}</LinkLag><LagFormat>{format}</LagFormat></PredecessorLink>"
                );
            }
        }
        xml.push_str("</Task>\n");
    }
    xml.push_str("</Tasks>\n</Project>\n");
    xml
}

/// The project's calendar: the working days of the week (8:00–12:00, 13:00–17:00) and each
/// holiday as a day off.
fn calendar(xml: &mut String, data: &ScheduleData) {
    xml.push_str("<Calendars>\n<Calendar><UID>1</UID><Name>Metra</Name><IsBaseCalendar>1</IsBaseCalendar><BaseCalendarUID>-1</BaseCalendarUID><WeekDays>\n");
    // Project counts from Sunday (1); Metra's week from Monday (0).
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
    for holiday in data.calendar.holidays() {
        let _ = writeln!(xml, "<WeekDay><DayType>0</DayType><DayWorking>0</DayWorking><TimePeriod><FromDate>{holiday}T00:00:00</FromDate><ToDate>{holiday}T23:59:00</ToDate></TimePeriod></WeekDay>");
    }
    xml.push_str("</WeekDays></Calendar>\n</Calendars>\n");
}

/// A text as XML character data.
fn escape(text: &str) -> String {
    let mut escaped = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => escaped.push_str("&amp;"),
            '<' => escaped.push_str("&lt;"),
            '>' => escaped.push_str("&gt;"),
            '"' => escaped.push_str("&quot;"),
            // Control characters are not allowed in XML 1.0.
            c if c.is_control() && !matches!(c, '\t' | '\n' | '\r') => {}
            c => escaped.push(c),
        }
    }
    escaped
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::calendario::{Calendar, Date};
    use crate::dependencias::Link;
    use crate::ruta_critica::schedule;
    use crate::tareas::TaskSettings;
    use crate::tareas::tests::item;

    #[test]
    fn the_project_goes_with_its_links_and_calendar() {
        let mut a = item("01", 20., 10.);
        a.item = "Excavación <zanjas> & cimientos".into();
        let b = item("02", 30., 10.);
        let mut settings = FxHashMap::default();
        settings.insert(b.id.clone(), TaskSettings { links: vec![Link { from: a.id.clone(), kind: LinkKind::StartStart, lag: 1, calendar: false }], progress: 50., ..Default::default() });
        let items = vec![a, b];
        let data = ScheduleData {
            start: Date::parse("2026-01-05"),
            end: None,
            term: None,
            limits: Default::default(),
            resource_limits: Vec::new(),
            calendar: Calendar::new(0b1_1111, vec![Date::parse("2026-01-07").unwrap()]).unwrap(),
            tasks: settings,
        };
        let plan = schedule(&items, &data.tasks, &data.calendar, Date::parse("2026-01-05").unwrap());
        let xml = project_xml("Casa & Co", &items, &data, &plan);
        assert!(xml.contains("<Name>Casa &amp; Co</Name>"));
        assert!(xml.contains("<Name>Excavación &lt;zanjas&gt; &amp; cimientos</Name>"));
        assert!(xml.contains("<PredecessorUID>1</PredecessorUID><Type>3</Type><CrossProject>0</CrossProject><LinkLag>4800</LinkLag>"), "CC+1 day");
        assert!(xml.contains("<Duration>PT16H0M0S</Duration>"), "2 days of 8 h");
        assert!(xml.contains("<PercentComplete>50</PercentComplete>"));
        assert!(xml.contains("<DayType>1</DayType><DayWorking>0</DayWorking>"), "Sunday off");
        assert!(xml.contains("<DayType>2</DayType><DayWorking>1</DayWorking>"), "Monday worked");
        assert!(xml.contains("<FromDate>2026-01-07T00:00:00</FromDate>"), "the holiday");
        assert_eq!(xml.matches("<Task>").count(), 3, "the project's summary and two partidas");
    }
}
