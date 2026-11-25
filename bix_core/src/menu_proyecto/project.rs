use crate::comun::DomainError;
use crate::cronograma::{Calendar, DEFAULT_WEEK, Date, peru_holidays};

pub const MAX_PROJECT_NAME_CHARS: usize = 500;

#[derive(Debug, Clone, PartialEq)]
pub struct Project {
    pub name: String,
    pub client: Option<String>,
    pub district: Option<String>,
    pub province: Option<String>,
    pub department: Option<String>,
    pub address: Option<String>,
    pub start_date: Option<String>,
    pub end_date: Option<String>,
    pub status: Option<String>,
    /// Plazo de ejecución in calendar days.
    pub term_days: Option<u32>,
}

/// The longest term accepted: a hundred years of calendar days.
pub const MAX_TERM_DAYS: u32 = 36_500;

/// How a plazo de ejecución is counted in the project's form. Only the calendar days and the
/// end date are saved: the unit just says how to reach them.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TermUnit {
    #[default]
    CalendarDays,
    /// Monday to Saturday without Peru's holidays (the cronograma's default calendar).
    WorkDays,
    /// Whole months: from the 15th, one month ends on the 14th of the next.
    Months,
}

impl TermUnit {
    /// The last day of a plazo of `term` units starting on `start` (itself included). None for
    /// no term or one longer than [`MAX_TERM_DAYS`] days.
    pub fn end(self, start: Date, term: u32) -> Option<Date> {
        if term == 0 || term > MAX_TERM_DAYS {
            return None;
        }
        let end = match self {
            Self::CalendarDays => start.add_days(term as i32 - 1),
            Self::WorkDays => {
                let (year, _, _) = start.ymd();
                // Some 300 working days a year: the holidays of every year the plazo can reach.
                let years = year..=year + (term / 280) as i32 + 1;
                let calendar = Calendar::new(DEFAULT_WEEK, years.flat_map(peru_holidays).collect()).ok()?;
                calendar.work_days(start, term as usize).date(term - 1)
            }
            Self::Months => {
                let (year, month, day) = start.ymd();
                let months = month - 1 + term;
                let (year, month) = (year + (months / 12) as i32, months % 12 + 1);
                // The day before the same day `term` months later; a month without that day
                // (31 February) ends on its last.
                let next = match Date::new(year, month, day) {
                    Some(next) => next,
                    None => Date::new(year, month, 1)?.next_month(),
                };
                next.add_days(-1)
            }
        };
        (term_days(start, end)? <= MAX_TERM_DAYS).then_some(end)
    }
}

/// The calendar days from `start` to `end`, both included; none when `end` comes first.
pub fn term_days(start: Date, end: Date) -> Option<u32> {
    u32::try_from(end.days() - start.days() + 1).ok().filter(|days| *days > 0)
}

impl Project {
    pub fn new(name: &str) -> Result<Self, DomainError> {
        let name = validate_name(name)?;
        Ok(Self { name, client: None, district: None, province: None, department: None, address: None, start_date: None, end_date: None, status: None, term_days: None })
    }

    pub fn validate(&self) -> Result<(), DomainError> {
        validate_name(&self.name)?;
        for date in [&self.start_date, &self.end_date].into_iter().flatten() {
            if !valid_date(date) {
                return Err(DomainError::BadDate);
            }
        }
        if self.term_days.is_some_and(|days| days == 0 || days > MAX_TERM_DAYS) {
            return Err(DomainError::TermDays { max: MAX_TERM_DAYS });
        }
        if let (Some(start), Some(end)) = (&self.start_date, &self.end_date)
            && end < start
        {
            return Err(DomainError::DateOrder);
        }
        Ok(())
    }
}

fn validate_name(value: &str) -> Result<String, DomainError> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return Err(DomainError::EmptyName);
    }
    if trimmed.chars().count() > MAX_PROJECT_NAME_CHARS {
        return Err(DomainError::NameTooLong { max: MAX_PROJECT_NAME_CHARS });
    }
    Ok(trimmed.to_string())
}

fn valid_date(value: &str) -> bool {
    let bytes = value.as_bytes();
    if bytes.len() != 10 || bytes[4] != b'-' || bytes[7] != b'-' || bytes.iter().enumerate().any(|(i, c)| i != 4 && i != 7 && !c.is_ascii_digit()) {
        return false;
    }
    let Ok(year) = value[..4].parse::<u16>() else {
        return false;
    };
    let Ok(month) = value[5..7].parse::<usize>() else {
        return false;
    };
    let Ok(day) = value[8..].parse::<u8>() else {
        return false;
    };
    let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
    let days = [31, if leap { 29 } else { 28 }, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31];
    year > 0 && (1..=12).contains(&month) && day > 0 && day <= days[month - 1]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates_follow_the_calendar_and_project_order() {
        assert!(valid_date("2024-02-29"));
        for invalid in ["2025-02-29", "2026-04-31", "0000-01-01", "2026-00-12", "2026-01-00", "not-a-date"] {
            assert!(!valid_date(invalid), "{invalid}");
        }
        let mut project = Project::new("Test").unwrap();
        project.start_date = Some("2026-10-26".into());
        project.end_date = Some("2026-10-25".into());
        assert!(project.validate().is_err());
    }

    #[test]
    fn the_term_is_one_day_to_a_hundred_years() {
        let mut project = Project::new("Test").unwrap();
        for (days, valid) in [(None, true), (Some(1), true), (Some(MAX_TERM_DAYS), true), (Some(0), false), (Some(MAX_TERM_DAYS + 1), false)] {
            project.term_days = days;
            assert_eq!(project.validate().is_ok(), valid, "{days:?}");
        }
    }

    #[test]
    fn a_term_reaches_its_end_by_days_working_days_or_months() {
        let d = |text: &str| Date::parse(text).unwrap();
        // From Wednesday 15 July 2026: 30 calendar days end on 13 August.
        assert_eq!(TermUnit::CalendarDays.end(d("2026-07-15"), 30), Some(d("2026-08-13")));
        // Monday to Saturday, 23, 28 and 29 July are holidays: 6 working days end on Tuesday 21,
        // 12 on Friday 31.
        assert_eq!(TermUnit::WorkDays.end(d("2026-07-15"), 6), Some(d("2026-07-21")));
        assert_eq!(TermUnit::WorkDays.end(d("2026-07-15"), 12), Some(d("2026-07-31")));
        // Months: from the 15th to the 14th; from 31 January, one month ends on 28 February.
        assert_eq!(TermUnit::Months.end(d("2026-07-15"), 1), Some(d("2026-08-14")));
        assert_eq!(TermUnit::Months.end(d("2026-07-15"), 6), Some(d("2027-01-14")));
        assert_eq!(TermUnit::Months.end(d("2026-01-31"), 1), Some(d("2026-02-28")));
        assert_eq!(TermUnit::CalendarDays.end(d("2026-07-15"), 0), None);
        assert_eq!(TermUnit::Months.end(d("2026-07-15"), MAX_TERM_DAYS), None, "longer than a hundred years");
        assert_eq!(term_days(d("2026-07-15"), d("2026-08-13")), Some(30));
        assert_eq!(term_days(d("2026-07-15"), d("2026-07-14")), None);
    }

    #[test]
    fn project_name_allows_500_characters_and_rejects_501() {
        assert!(Project::new(&"a".repeat(MAX_PROJECT_NAME_CHARS)).is_ok());
        assert!(Project::new(&"a".repeat(MAX_PROJECT_NAME_CHARS + 1)).is_err());
        // The limit counts Unicode characters, not UTF-8 bytes.
        assert!(Project::new(&"ñ".repeat(MAX_PROJECT_NAME_CHARS)).is_ok());
    }
}
