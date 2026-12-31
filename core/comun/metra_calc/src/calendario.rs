//! Calendario laboral: dates without a time zone (`Date`, days since 1970-01-01), the days of the
//! week the works go on and the holidays (`Calendar`), and the run of working days from the
//! start of the works (`WorkDays`), which turns a working-day count into a date and back.
//!
//! The schedule counts in working days: a partida of 3 days that starts on a Friday with
//! Saturday and Sunday off ends on Tuesday. Dates are only how those counts are shown.

use std::fmt;

/// The longest term accepted: a hundred years of calendar days.
pub const MAX_TERM_DAYS: u32 = 36_500;

/// The calendar days from `start` to `end`, both included; none when `end` comes first.
pub fn term_days(start: Date, end: Date) -> Option<u32> {
    u32::try_from(i64::from(end.days()) - i64::from(start.days()) + 1).ok().filter(|days| *days > 0)
}

/// A day of the civil calendar, as days since 1970-01-01 (negative before).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Date(i32);

impl Date {
    /// The day `year`-`month`-`day`, or none when it does not exist (30 February).
    pub fn new(year: i32, month: u32, day: u32) -> Option<Self> {
        let days_in = days_in_month(year, month)?;
        (day >= 1 && day <= days_in).then(|| Self(days_from_civil(year, month, day)))
    }

    /// Today, by the clock in UTC (a few hours off at night in Peru: the schedule's "hoy"
    /// line only needs the day).
    pub fn today() -> Self {
        let seconds = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |since| since.as_secs());
        Self(i32::try_from(seconds / 86_400).unwrap_or(0))
    }

    pub const fn from_days(days: i32) -> Self {
        Self(days)
    }

    pub const fn days(self) -> i32 {
        self.0
    }

    /// Year, month (1–12) and day (1–31).
    pub fn ymd(self) -> (i32, u32, u32) {
        civil_from_days(self.0)
    }

    /// 0 Monday … 6 Sunday.
    pub fn weekday(self) -> u32 {
        // 1970-01-01 was a Thursday (3).
        (self.0 + 3).rem_euclid(7) as u32
    }

    pub fn add_days(self, days: i32) -> Self {
        Self(self.0 + days)
    }

    /// The first day of its month.
    pub fn month_start(self) -> Self {
        let (year, month, _) = self.ymd();
        Self(days_from_civil(year, month, 1))
    }

    /// The first day of the month after.
    pub fn next_month(self) -> Self {
        let (year, month, _) = self.ymd();
        let (year, month) = if month == 12 { (year + 1, 1) } else { (year, month + 1) };
        Self(days_from_civil(year, month, 1))
    }

    /// The Monday of its week.
    pub fn week_start(self) -> Self {
        Self(self.0 - self.weekday() as i32)
    }

    /// Reads `2026-03-15` (as stored) or `15/03/2026` (as typed in Peru), spaces around allowed.
    pub fn parse(text: &str) -> Option<Self> {
        let text = text.trim();
        let number = |part: &str| part.trim().parse::<u32>().ok();
        if let Some((year, rest)) = text.split_once('-') {
            let (month, day) = rest.split_once('-')?;
            return Self::new(year.trim().parse().ok()?, number(month)?, number(day)?);
        }
        let mut parts = text.split('/');
        let (day, month, year) = (number(parts.next()?)?, number(parts.next()?)?, parts.next()?.trim().parse::<i32>().ok()?);
        if parts.next().is_some() {
            return None;
        }
        // A two-digit year is this century's.
        let year = if (0..100).contains(&year) { 2000 + year } else { year };
        Self::new(year, month, day)
    }

    /// `15/03/2026`, as shown and printed.
    /// Formats directly into a stack buffer instead of going through `std::fmt`.
    pub fn display(self) -> String {
        let (year, month, day) = self.ymd();
        if (0..=9999).contains(&year) {
            let y = year as u32;
            let buf = [
                b'0' + (day / 10) as u8,
                b'0' + (day % 10) as u8,
                b'/',
                b'0' + (month / 10) as u8,
                b'0' + (month % 10) as u8,
                b'/',
                b'0' + ((y / 1000) % 10) as u8,
                b'0' + ((y / 100) % 10) as u8,
                b'0' + ((y / 10) % 10) as u8,
                b'0' + (y % 10) as u8,
            ];
            return std::str::from_utf8(&buf).expect("ASCII date").to_owned();
        }
        format!("{day:02}/{month:02}/{year}")
    }
}

/// `2026-03-15`, as stored.
impl fmt::Display for Date {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (year, month, day) = self.ymd();
        write!(f, "{year:04}-{month:02}-{day:02}")
    }
}

fn days_in_month(year: i32, month: u32) -> Option<u32> {
    let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
    Some(match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if leap => 29,
        2 => 28,
        _ => return None,
    })
}

/// Days since 1970-01-01 of a civil date (H. Hinnant's algorithm, exact for any year).
fn days_from_civil(year: i32, month: u32, day: u32) -> i32 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = year.div_euclid(400);
    let year_of_era = year.rem_euclid(400);
    let month = month as i32;
    let day_of_year = (153 * (if month > 2 { month - 3 } else { month + 9 }) + 2) / 5 + day as i32 - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    era * 146_097 + day_of_era - 719_468
}

fn civil_from_days(days: i32) -> (i32, u32, u32) {
    let days = days + 719_468;
    let era = days.div_euclid(146_097);
    let day_of_era = days.rem_euclid(146_097);
    let year_of_era = (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let mp = (5 * day_of_year + 2) / 153;
    let day = (day_of_year - (153 * mp + 2) / 5 + 1) as u32;
    let month = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    let year = year_of_era + era * 400 + i32::from(month <= 2);
    (year, month, day)
}

/// A week without a working day: a schedule on it would never end. `metra_core` says it as
/// `Rule::NoWorkdays`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NoWorkdays;

/// Monday to Saturday: the usual week of a works in Peru (48 hours).
pub const DEFAULT_WEEK: u8 = 0b0011_1111;

/// When the works go on: the days of the week (bit 0 Monday … bit 6 Sunday) and the holidays.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Calendar {
    week: u8,
    /// Sorted, without repeats.
    holidays: Vec<Date>,
    /// Subset of `holidays` that fall on a working weekday (sorted, without repeats),
    /// precomputed so `workdays_between` runs in O(log H) without double-counting non-working days.
    working_holidays: Vec<Date>,
}

impl Default for Calendar {
    fn default() -> Self {
        Self { week: DEFAULT_WEEK, holidays: Vec::new(), working_holidays: Vec::new() }
    }
}

impl Calendar {
    /// A week with at least one working day; holidays in any order (repeats dropped).
    pub fn new(week: u8, mut holidays: Vec<Date>) -> Result<Self, NoWorkdays> {
        let week = week & 0x7f;
        if week == 0 {
            return Err(NoWorkdays);
        }
        holidays.sort_unstable();
        holidays.dedup();
        let working_holidays = holidays.iter().copied().filter(|d| week & (1 << d.weekday()) != 0).collect();
        Ok(Self { week, holidays, working_holidays })
    }

    pub fn week(&self) -> u8 {
        self.week
    }

    pub fn holidays(&self) -> &[Date] {
        &self.holidays
    }

    /// Whether `weekday` (0 Monday … 6 Sunday) is worked.
    #[inline]
    pub fn works_on(&self, weekday: u32) -> bool {
        self.week & (1 << weekday) != 0
    }

    #[inline]
    pub fn is_workday(&self, date: Date) -> bool {
        self.works_on(date.weekday()) && self.working_holidays.binary_search(&date).is_err()
    }

    /// How many working days go from `start` to `end`, both included: the days of a partida
    /// whose finish is picked. None when `end` comes before `start`. Runs in O(log H).
    pub fn workdays_between(&self, start: Date, end: Date) -> Option<u32> {
        if end < start {
            return None;
        }
        let total = u64::try_from(i64::from(end.days()) - i64::from(start.days()) + 1).ok()?;
        let full_weeks = total / 7;
        let rem = (total % 7) as u32;
        let per_week = u64::from(self.week.count_ones());
        let doubled = u16::from(self.week) | (u16::from(self.week) << 7);
        let rem_mask = (1_u16 << rem) - 1;
        let rem_work = u64::from(((doubled >> start.weekday()) & rem_mask).count_ones());
        let lo = self.working_holidays.partition_point(|&d| d < start);
        let hi = self.working_holidays.partition_point(|&d| d <= end);
        let off_holidays = (hi - lo) as u64;
        let count = full_weeks * per_week + rem_work - off_holidays;
        u32::try_from(count).ok()
    }

    /// The first working day on or after `date`.
    pub fn first_workday_on_or_after(&self, mut date: Date) -> Date {
        while !self.is_workday(date) {
            date = date.add_days(1);
        }
        date
    }

    /// The last working day on or before `date`.
    pub fn last_workday_on_or_before(&self, mut date: Date) -> Date {
        while !self.is_workday(date) {
            date = date.add_days(-1);
        }
        date
    }

    /// The `index`-th working day from `start` (0: first working day on or after `start`),
    /// without allocating a `WorkDays` table.
    pub fn nth_workday(&self, start: Date, index: u32) -> Date {
        let per_week = self.week.count_ones();
        if per_week == 0 {
            return start;
        }
        if self.working_holidays.is_empty() {
            let full_weeks = index / per_week;
            let mut rem = index % per_week;
            let mut day = start.add_days(i32::try_from(u64::from(full_weeks) * 7).unwrap_or(i32::MAX / 2));
            loop {
                if self.works_on(day.weekday()) {
                    if rem == 0 {
                        return day;
                    }
                    rem -= 1;
                }
                day = day.add_days(1);
            }
        }
        let target = u64::from(index) + 1;
        let h = u64::try_from(self.working_holidays.len()).unwrap_or(0);
        let max_offset = i32::MAX.saturating_sub(start.days());
        let lo_u64 = (u64::from(index) / u64::from(per_week)) * 7;
        let hi_u64 = ((u64::from(index) + h) / u64::from(per_week) + 2) * 7;
        let mut lo: i32 = i32::try_from(lo_u64).unwrap_or(max_offset).min(max_offset);
        let mut hi: i32 = i32::try_from(hi_u64).unwrap_or(max_offset).min(max_offset);
        while u64::from(self.workdays_between(start, start.add_days(hi)).unwrap_or(0)) < target {
            let next_hi = hi.saturating_mul(2).min(max_offset);
            if next_hi <= hi {
                break;
            }
            hi = next_hi;
        }
        while lo < hi {
            let mid = lo + (hi - lo) / 2;
            if u64::from(self.workdays_between(start, start.add_days(mid)).unwrap_or(0)) >= target {
                hi = mid;
            } else {
                lo = mid + 1;
            }
        }
        start.add_days(lo)
    }

    /// The working days from `start` (itself, if worked), as many as `count`.
    pub fn work_days(&self, start: Date, count: usize) -> WorkDays {
        let mut days = WorkDays { calendar: self.clone(), list: Vec::with_capacity(count.max(1)), next: start };
        days.extend_to(count.max(1));
        days
    }
}

/// The working days from the start of the works, in order: day 0 is the first. Grows as far
/// as it is asked (a schedule asks once for its whole length).
#[derive(Clone, Debug)]
pub struct WorkDays {
    calendar: Calendar,
    list: Vec<Date>,
    /// The first date not looked at yet.
    next: Date,
}

impl WorkDays {
    fn extend_to(&mut self, count: usize) {
        if self.list.len() >= count {
            return;
        }
        self.list.reserve(count - self.list.len());
        let holidays = &self.calendar.working_holidays;
        let mut hi = holidays.partition_point(|&d| d < self.next);
        while self.list.len() < count {
            while hi < holidays.len() && holidays[hi] < self.next {
                hi += 1;
            }
            let is_holiday = hi < holidays.len() && holidays[hi] == self.next;
            if self.calendar.works_on(self.next.weekday()) && !is_holiday {
                self.list.push(self.next);
            }
            self.next = self.next.add_days(1);
        }
    }

    /// The date of working day `index` (0: the first).
    pub fn date(&mut self, index: u32) -> Date {
        self.extend_to(index as usize + 1);
        self.list[index as usize]
    }

    /// The date of a day already reached (`date` grew the list to it), else computed on the fly.
    pub fn known(&self, index: u32) -> Date {
        if let Some(&date) = self.list.get(index as usize) {
            return date;
        }
        match self.list.first() {
            Some(&first) => self.calendar.nth_workday(first, index),
            None => self.next,
        }
    }

    /// The first working day on or after `date`, as an index; 0 for a date before the start.
    /// Runs in O(log H) without mutating or cloning `WorkDays`.
    pub fn index_on_or_after(&self, date: Date) -> u32 {
        let Some(&first) = self.list.first() else {
            return 0;
        };
        if date <= first {
            return 0;
        }
        self.calendar.workdays_between(first, date.add_days(-1)).unwrap_or(0)
    }

    /// How many of the days known so far: what was reached.
    pub fn len(&self) -> usize {
        self.list.len()
    }

    pub fn is_empty(&self) -> bool {
        self.list.is_empty()
    }

    pub fn calendar(&self) -> &Calendar {
        &self.calendar
    }
}

/// Peru's national holidays of `year` (Ley 31421 and later): the fixed ones plus Jueves and
/// Viernes Santo. The ones a law created count from the year it did.
pub fn peru_holidays(year: i32) -> Vec<Date> {
    const FIXED: [(u32, u32, i32); 14] =
        [(1, 1, 0), (5, 1, 0), (6, 7, 2022), (6, 29, 0), (7, 23, 2024), (7, 28, 0), (7, 29, 0), (8, 6, 2022), (8, 30, 0), (10, 8, 0), (11, 1, 0), (12, 8, 0), (12, 9, 2022), (12, 25, 0)];
    let easter = easter(year);
    let mut days: Vec<Date> = FIXED.iter().filter(|(_, _, since)| year >= *since).filter_map(|(month, day, _)| Date::new(year, *month, *day)).collect();
    days.extend([easter.add_days(-3), easter.add_days(-2)]);
    days.sort_unstable();
    days
}

/// Easter Sunday of the Gregorian calendar (the anonymous algorithm).
fn easter(year: i32) -> Date {
    let (a, b, c) = (year % 19, year / 100, year % 100);
    let (d, e) = (b / 4, b % 4);
    let f = (b + 8) / 25;
    let g = (b - f + 1) / 3;
    let h = (19 * a + b - d - g + 15) % 30;
    let (i, k) = (c / 4, c % 4);
    let l = (32 + 2 * e + 2 * i - h - k) % 7;
    let m = (a + 11 * h + 22 * l) / 451;
    let month = (h + l - 7 * m + 114) / 31;
    let day = (h + l - 7 * m + 114) % 31 + 1;
    Date(days_from_civil(year, month as u32, day as u32))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(text: &str) -> Date {
        Date::parse(text).unwrap()
    }

    #[test]
    fn peru_holidays_include_holy_week() {
        let days = peru_holidays(2026);
        assert_eq!(days.len(), 16);
        assert!(days.contains(&d("2026-04-02")) && days.contains(&d("2026-04-03")), "Easter 2026 is 5 April");
        assert!(days.contains(&d("2026-07-23")));
        assert!(!peru_holidays(2021).contains(&d("2021-06-07")), "not yet a holiday");
        assert_eq!(easter(2025), d("2025-04-20"));
    }

    #[test]
    fn dates_read_write_and_count_days() {
        assert_eq!(Date::new(1970, 1, 1).unwrap().days(), 0);
        assert_eq!(d("2026-03-15"), d("15/03/2026"));
        assert_eq!(d("15/3/26"), d("2026-03-15"), "a short year is this century's");
        assert_eq!(d("2024-02-29").to_string(), "2024-02-29");
        assert!(Date::parse("2025-02-29").is_none(), "not a leap year");
        assert!(Date::parse("32/01/2026").is_none());
        assert!(Date::parse("1/2/3/4").is_none());
        assert_eq!(d("2026-03-15").display(), "15/03/2026");
        assert_eq!(d("2026-11-23").weekday(), 0, "a Monday");
        assert_eq!(d("2026-11-29").weekday(), 6, "a Sunday");
        assert_eq!(d("2026-12-31").add_days(1), d("2027-01-01"));
        assert_eq!(d("2026-02-17").month_start(), d("2026-02-01"));
        assert_eq!(d("2026-12-17").next_month(), d("2027-01-01"));
        assert_eq!(d("2026-11-26").week_start(), d("2026-11-23"));
        for days in [-800_000, -1, 0, 59, 10_957, 20_000, 700_000] {
            let date = Date::from_days(days);
            let (year, month, day) = date.ymd();
            assert_eq!(Date::new(year, month, day), Some(date), "round trip of {days}");
        }
    }

    #[test]
    fn working_days_skip_the_week_off_and_holidays() {
        assert_eq!(Calendar::new(0, Vec::new()), Err(NoWorkdays));
        // Monday to Friday, with Wednesday 25 a holiday.
        let calendar = Calendar::new(0b1_1111, vec![d("2026-11-25"), d("2026-11-25")]).unwrap();
        assert_eq!(calendar.holidays().len(), 1, "repeats dropped");
        assert!(!calendar.is_workday(d("2026-11-28")), "Saturday off");
        // Monday 23 to Monday 30: the holiday and the weekend are not worked.
        assert_eq!(calendar.workdays_between(d("2026-11-23"), d("2026-11-30")), Some(5));
        assert_eq!(calendar.workdays_between(d("2026-11-23"), d("2026-11-23")), Some(1));
        assert_eq!(calendar.workdays_between(d("2026-11-24"), d("2026-11-23")), None);
        let mut days = calendar.work_days(d("2026-11-22"), 3);
        // Sunday 22 is off: day 0 is Monday 23, then Tuesday 24, Thursday 26.
        assert_eq!(days.date(0), d("2026-11-23"));
        assert_eq!(days.date(2), d("2026-11-26"));
        assert_eq!(days.date(4), d("2026-11-30"), "grows on demand past the weekend");
        assert_eq!(days.index_on_or_after(d("2026-11-25")), 2, "a holiday counts as the next working day");
        assert_eq!(days.index_on_or_after(d("2026-11-01")), 0, "before the start");
        assert_eq!(days.index_on_or_after(d("2026-12-31")), 27);
        assert_eq!(days.known(2), d("2026-11-26"));
    }

    #[test]
    fn fast_workdays_between_and_nth_workday_match_brute_force() {
        // Include holidays on Sunday (non-working), Saturday, and working weekdays.
        let mut holidays = peru_holidays(2026);
        holidays.extend(peru_holidays(2027));
        holidays.push(d("2026-01-04")); // Sunday
        for week in [0b000_0001_u8, 0b001_1111, DEFAULT_WEEK, 0b111_1111, 0b101_0101] {
            let cal = Calendar::new(week, holidays.clone()).unwrap();
            let start = d("2026-01-01");
            let mut brute = 0_u32;
            for offset in 0..420 {
                let end = start.add_days(offset);
                if cal.is_workday(end) {
                    brute += 1;
                    assert_eq!(cal.nth_workday(start, brute - 1), end, "nth_workday mismatch for week={week:#b} index={}", brute - 1);
                }
                assert_eq!(cal.workdays_between(start, end), Some(brute), "workdays_between mismatch at {end} for week={week:#b}");
            }
            // Also verify WorkDays::index_on_or_after(&self) without cloning or mutating.
            let wd = cal.work_days(start, 1);
            assert_eq!(wd.len(), 1);
            for offset in [-5, 0, 1, 7, 30, 180, 400] {
                let target = start.add_days(offset);
                let expected = if target <= wd.known(0) { 0 } else { cal.workdays_between(wd.known(0), target.add_days(-1)).unwrap_or(0) };
                assert_eq!(wd.index_on_or_after(target), expected);
            }
        }
        let cal = Calendar::new(DEFAULT_WEEK, vec![d("2026-01-10")]).unwrap(); // Sat 10 holiday, Sun 11 off
        assert_eq!(cal.last_workday_on_or_before(d("2026-01-11")), d("2026-01-09"));
        assert_eq!(cal.first_workday_on_or_after(d("2026-01-10")), d("2026-01-12"));
    }
}
