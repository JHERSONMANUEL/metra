//! Dates as both programs keep them: ISO (`2026-07-28`) in Metra, `dd/mm/aaaa` or
//! `aaaa-mm-dd hh:mm:ss` in Delphin; and working days over a week and holidays, to carry a
//! cronograma and check its finishes.
//!
//! The calendar arithmetic is Metra's own (`metra_calc::calendario`); only the text of each program's
//! dates and Delphin's way of counting a week without working days live here.

use metra_calc::calendario::Date;

/// `14/08/2017` or `2017-08-14 00:00:00` → `2017-08-14`, when it is a real date.
pub fn iso_date(text: &str) -> Option<String> {
    let text = text.trim();
    let (y, m, d): (i64, u32, u32) = if let Some((d, rest)) = text.split_once('/') {
        let (m, y) = rest.split_once('/')?;
        (y.trim().get(..4).unwrap_or(y.trim()).parse().ok()?, m.trim().parse().ok()?, d.trim().parse().ok()?)
    } else {
        let date = text.get(..10)?;
        let mut parts = date.split('-');
        (parts.next()?.parse().ok()?, parts.next()?.parse().ok()?, parts.next()?.parse().ok()?)
    };
    valid(y, m, d).then(|| format!("{y:04}-{m:02}-{d:02}"))
}

fn valid(y: i64, m: u32, d: u32) -> bool {
    (1000..=9999).contains(&y) && Date::new(y as i32, m, d).is_some()
}

/// An ISO date that exists, from its parts.
pub fn date(y: i64, m: u32, d: u32) -> Option<String> {
    valid(y, m, d).then(|| format!("{y:04}-{m:02}-{d:02}"))
}

/// Days since 1970-01-01 of an ISO date (Metra's calendar, `metra_calc`).
pub fn days(iso: &str) -> i64 {
    let year: i32 = iso.get(..4).and_then(|v| v.parse().ok()).unwrap_or(1970);
    let month: u32 = iso.get(5..7).and_then(|v| v.parse().ok()).unwrap_or(1);
    let day: i32 = iso.get(8..10).and_then(|v| v.parse().ok()).unwrap_or(1);
    // A day past its month (neither program writes one) runs on into the next.
    Date::new(year, month, 1).map_or(0, |first| i64::from(first.add_days(day - 1).days()))
}

/// The ISO date `n` days after 1970-01-01.
pub fn from_days(n: i64) -> String {
    Date::from_days(n as i32).to_string()
}

/// The day of the week, 0 Monday … 6 Sunday.
pub fn weekday(n: i64) -> u32 {
    Date::from_days(n as i32).weekday()
}

/// Delphin's way of writing a date in `proyecto`: `dd/mm/aaaa`.
pub fn delphin_date(iso: &str) -> String {
    match (iso.get(8..10), iso.get(5..7), iso.get(..4)) {
        (Some(d), Some(m), Some(y)) => format!("{d}/{m}/{y}"),
        _ => iso.to_owned(),
    }
}

/// The working days: the week (bit 0 Monday … bit 6 Sunday) and the holidays pre-parsed as day
/// counts (sorted), so `works(n)` allocates nothing per day tested.
pub struct Calendar {
    pub week: u8,
    holidays: Vec<i64>,
}

impl Calendar {
    pub fn new(week: u8, holidays: &[String]) -> Self {
        let mut parsed: Vec<i64> = holidays.iter().map(|h| days(h)).collect();
        parsed.sort_unstable();
        parsed.dedup();
        Self { week, holidays: parsed }
    }

    pub fn works(&self, n: i64) -> bool {
        // A week with no working day would never end a task: every day counts then. Metra refuses
        // such a week (`Calendar::new`), but a Delphin file may carry one: read as Delphin does.
        let week = if self.week & 0x7f == 0 { 0x7f } else { self.week };
        week & (1 << weekday(n)) != 0 && self.holidays.binary_search(&n).is_err()
    }

    /// The last day of a task of `length` working days that starts on `start` (or on the
    /// first working day after it); a hito (0 days) ends where it starts.
    pub fn finish(&self, start: &str, length: u32) -> String {
        let mut n = days(start);
        if length == 0 {
            return start.to_owned();
        }
        let mut left = length;
        // A bound so a calendar of holidays only cannot loop forever.
        for _ in 0..length as i64 * 7 + 3660 {
            if self.works(n) {
                left -= 1;
                if left == 0 {
                    break;
                }
            }
            n += 1;
        }
        from_days(n)
    }

    /// The working days from `start` to `finish`, both counted.
    pub fn length(&self, start: &str, finish: &str) -> u32 {
        (days(start)..=days(finish)).filter(|&n| self.works(n)).count() as u32
    }

    /// `n` if it is a working day, else the next one.
    #[cfg(test)]
    pub fn next_work(&self, n: i64) -> i64 {
        (n..n + 3660).find(|&d| self.works(d)).unwrap_or(n)
    }

    /// The day `k` working days after `n` (before it when `k` is negative); `n` itself when 0.
    #[cfg(test)]
    pub fn add(&self, n: i64, k: i64) -> i64 {
        let step = k.signum();
        let mut left = k.abs();
        let mut day = n;
        let mut guard = left * 7 + 3660;
        while left > 0 && guard > 0 {
            day += step;
            guard -= 1;
            if self.works(day) {
                left -= 1;
            }
        }
        day
    }
}

/// Today (UTC), ISO.
#[cfg(test)]
pub fn today() -> String {
    Date::today().to_string()
}

/// Delphin's way of writing a date in `costo_unitario` and `presupuesto`: `aaaa-mm-dd 00:00:00`.
#[cfg(test)]
pub fn delphin_stamp(iso: &str) -> String {
    format!("{iso} 00:00:00")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates_become_what_metra_takes() {
        assert_eq!(iso_date("14/08/2017").as_deref(), Some("2017-08-14"));
        assert_eq!(iso_date("2017-08-14 00:00:00").as_deref(), Some("2017-08-14"));
        assert_eq!(iso_date("31/02/2020"), None);
        assert_eq!(days("2018-05-13") - days("2017-08-14") + 1, 273);
        assert_eq!(from_days(days("2024-02-29")), "2024-02-29");
        assert_eq!(delphin_date("2025-11-01"), "01/11/2025");
    }

    /// Delphin's puente: 13 working days, Monday to Saturday, from Saturday 1 to Saturday 15
    /// of November 2025.
    #[test]
    fn working_days_count_as_delphins() {
        assert_eq!(weekday(days("2025-11-01")), 5);
        let holidays = vec!["2025-12-25".to_owned()];
        let calendar = Calendar::new(0b011_1111, &holidays);
        assert_eq!(calendar.finish("2025-11-01", 13), "2025-11-15");
        assert_eq!(calendar.length("2025-11-01", "2025-11-15"), 13);
        assert_eq!(calendar.finish("2025-12-24", 2), "2025-12-26");
        assert_eq!(calendar.finish("2025-11-02", 1), "2025-11-03", "a Sunday start moves to Monday");
        assert_eq!(calendar.finish("2025-11-02", 0), "2025-11-02");
        let saturday = days("2025-11-15");
        assert_eq!(from_days(calendar.add(saturday, 1)), "2025-11-17", "Sunday is skipped");
        assert_eq!(from_days(calendar.add(days("2025-11-17"), -1)), "2025-11-15");
        assert_eq!(from_days(calendar.next_work(days("2025-11-16"))), "2025-11-17");
    }
}
