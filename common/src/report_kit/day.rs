//! Calendar days, for reports that answer "as of" a date. **Shared file**;
//! see `report_kit.rs`.
//!
//! A plain year, month and day, like [`Month`], so that the reports depend on
//! neither site's date type. Each site's adapter converts its timestamps,
//! taking the day in UTC.

use std::fmt;

use super::month::Month;

/// A calendar day. Days order by date.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Day {
    pub year: i32,
    /// 1 through 12.
    pub month: u32,
    /// 1 through the length of the month.
    pub day: u32,
}

impl Day {
    pub fn new(year: i32, month: u32, day: u32) -> Option<Day> {
        let month = Month::new(year, month)?;
        (1..=days_in(month)).contains(&day).then_some(Day {
            year: month.year,
            month: month.month,
            day,
        })
    }

    /// Reads `YYYY-MM-DD`, as an `<input type="date">` writes it, or the
    /// start of an ISO timestamp.
    pub fn parse(text: &str) -> Option<Day> {
        let text = text.trim();
        let month = Month::parse(text)?;
        let day = text.get(8..10)?;

        if text.as_bytes().get(7) != Some(&b'-') || !day.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }

        if text.len() > 10 && !matches!(text.as_bytes()[10], b'T' | b' ') {
            return None;
        }

        Day::new(month.year, month.month, day.parse().ok()?)
    }

    /// The last day of `month`.
    pub fn last_of(month: Month) -> Day {
        Day {
            year: month.year,
            month: month.month,
            day: days_in(month),
        }
    }

    /// The month it falls in.
    pub fn month(self) -> Month {
        Month {
            year: self.year,
            month: self.month,
        }
    }

    /// "1 Dec 2025".
    pub fn label(self) -> String {
        format!("{} {}", self.day, self.month().short_label())
    }
}

impl fmt::Display for Day {
    /// `YYYY-MM-DD`, as an `<input type="date">` reads it.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:04}-{:02}-{:02}", self.year, self.month, self.day)
    }
}

fn days_in(month: Month) -> u32 {
    match month.month {
        2 if is_leap(month.year) => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

fn is_leap(year: i32) -> bool {
    (year % 4 == 0 && year % 100 != 0) || year % 400 == 0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn day(year: i32, month: u32, day: u32) -> Day {
        Day::new(year, month, day).unwrap()
    }

    #[test]
    fn days_parse_from_date_inputs_and_timestamps() {
        assert_eq!(Day::parse("2025-12-01"), Some(day(2025, 12, 1)));
        assert_eq!(Day::parse(" 2025-12-01 "), Some(day(2025, 12, 1)));
        assert_eq!(Day::parse("2025-12-01T17:30:14Z"), Some(day(2025, 12, 1)));
        assert_eq!(Day::parse("2025-12-01 17:30:14+00"), Some(day(2025, 12, 1)));
        assert_eq!(Day::parse("2025-12-01x"), None);
        assert_eq!(Day::parse("2025-12"), None);
        assert_eq!(Day::parse("2025-12-1"), None);
        assert_eq!(Day::parse("2025-12/01"), None);
        assert_eq!(Day::parse(""), None);
    }

    #[test]
    fn only_real_days_exist() {
        assert!(Day::new(2025, 2, 29).is_none());
        assert!(Day::new(2024, 2, 29).is_some());
        assert!(Day::new(2100, 2, 29).is_none());
        assert!(Day::new(2000, 2, 29).is_some());
        assert!(Day::new(2025, 4, 31).is_none());
        assert!(Day::new(2025, 1, 0).is_none());
        assert!(Day::new(2025, 13, 1).is_none());
        assert_eq!(Day::parse("2025-02-30"), None);
    }

    #[test]
    fn a_month_ends_on_its_last_day() {
        assert_eq!(Day::last_of(Month::new(2026, 2).unwrap()), day(2026, 2, 28));
        assert_eq!(Day::last_of(Month::new(2028, 2).unwrap()), day(2028, 2, 29));
        assert_eq!(
            Day::last_of(Month::new(2025, 12).unwrap()),
            day(2025, 12, 31)
        );
        assert_eq!(day(2025, 12, 31).month(), Month::new(2025, 12).unwrap());
    }

    #[test]
    fn days_order_by_date_and_write_themselves() {
        assert!(day(2025, 12, 31) < day(2026, 1, 1));
        assert!(day(2026, 1, 2) > day(2026, 1, 1));
        assert_eq!(day(2025, 12, 1).to_string(), "2025-12-01");
        assert_eq!(day(2025, 12, 1).label(), "1 Dec 2025");
    }
}
