//! When the Event Finder's visitor wants events, as orrery's
//! `src/finder/when.rs`: any time, one of the spans of days people ask for
//! ("today", "this weekend"), or a month they name. The spans are told by
//! name, not by date, so that a link to "this weekend" goes on meaning the
//! weekend to come. Weeks run from Monday to Sunday.

use jiff::{ToSpan, civil::Date};

/// How many months the finder offers by name, from this one on: enough to
/// reach any month of the coming year.
const MONTHS_OFFERED: i32 = 12;

/// When the visitor wants events.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum When {
    #[default]
    Any,
    Today,
    Tomorrow,
    ThisWeekend,
    ThisWeek,
    NextWeek,
    ThisMonth,
    NextMonth,

    /// A month they name.
    In(Month),
}

impl When {
    /// The choices that need nothing more said, in the order they're
    /// offered.
    pub const NAMED: [When; 8] = [
        When::Any,
        When::Today,
        When::Tomorrow,
        When::ThisWeekend,
        When::ThisWeek,
        When::NextWeek,
        When::ThisMonth,
        When::NextMonth,
    ];

    /// The parameter that says a month is named.
    pub const IN_MONTH: &'static str = "in-month";

    /// The choice an address makes: `month` matters only when `param` says
    /// one is named. One that names no month is no choice.
    pub fn from_params(param: &str, month: &str) -> When {
        if param == When::IN_MONTH {
            return Month::parse(month).map(When::In).unwrap_or_default();
        }
        When::NAMED
            .into_iter()
            .find(|when| when.param() == param)
            .unwrap_or_default()
    }

    pub fn param(self) -> &'static str {
        match self {
            When::Any => "any",
            When::Today => "today",
            When::Tomorrow => "tomorrow",
            When::ThisWeekend => "this-weekend",
            When::ThisWeek => "this-week",
            When::NextWeek => "next-week",
            When::ThisMonth => "this-month",
            When::NextMonth => "next-month",
            When::In(_) => When::IN_MONTH,
        }
    }

    pub fn label(self) -> String {
        match self {
            When::Any => "All events".into(),
            When::Today => "Today".into(),
            When::Tomorrow => "Tomorrow".into(),
            When::ThisWeekend => "This weekend".into(),
            When::ThisWeek => "This week".into(),
            When::NextWeek => "Next week".into(),
            When::ThisMonth => "This month".into(),
            When::NextMonth => "Next month".into(),
            When::In(month) => month.label(),
        }
    }

    /// The month named, if one is.
    pub fn month(self) -> Option<Month> {
        match self {
            When::In(month) => Some(month),
            _ => None,
        }
    }

    /// The first and last days wanted, both included, when today is
    /// `today`; `None` for any time.
    pub fn days(self, today: Date) -> Option<(Date, Date)> {
        let monday = today - i32::from(today.weekday().to_monday_zero_offset()).days();
        let week = |weeks: i32| {
            let first = monday + (7 * weeks).days();
            (first, first + 6.days())
        };
        match self {
            When::Any => None,
            When::Today => Some((today, today)),
            When::Tomorrow => {
                let tomorrow = today + 1.day();
                Some((tomorrow, tomorrow))
            }
            When::ThisWeekend => Some((monday + 5.days(), monday + 6.days())),
            When::ThisWeek => Some(week(0)),
            When::NextWeek => Some(week(1)),
            When::ThisMonth => Some(Month::of(today).days()),
            When::NextMonth => Some(Month::of(today).after(1).days()),
            When::In(month) => Some(month.days()),
        }
    }
}

/// A month of a year, known by its first day.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Month(Date);

impl Month {
    /// The month `date` is in.
    pub fn of(date: Date) -> Month {
        Month(date.first_of_month())
    }

    /// The month "YYYY-MM" names, of the years a finder could be asked for.
    fn parse(month: &str) -> Option<Month> {
        let first: Date = format!("{}-01", month.trim()).parse().ok()?;
        (2000..3000).contains(&first.year()).then_some(Month(first))
    }

    /// The months to offer when today is `today`: the coming year's, and
    /// `chosen`, if it's another, so that the form shows what was asked for.
    pub fn offered(today: Date, chosen: Option<Month>) -> Vec<Month> {
        let this = Month::of(today);
        let mut months: Vec<Month> = (0..MONTHS_OFFERED).map(|n| this.after(n)).collect();
        if let Some(chosen) = chosen.filter(|chosen| !months.contains(chosen)) {
            months.push(chosen);
            months.sort_by_key(|month| month.0);
        }
        months
    }

    fn after(self, months: i32) -> Month {
        Month(self.0 + months.months())
    }

    fn days(self) -> (Date, Date) {
        (self.0, self.0.last_of_month())
    }

    /// "YYYY-MM"
    pub fn param(self) -> String {
        self.0.strftime("%Y-%m").to_string()
    }

    pub fn label(self) -> String {
        self.0.strftime("%B %Y").to_string()
    }
}

#[cfg(test)]
mod tests {
    use assert2::check;

    use super::*;

    fn day(date: &str) -> Date {
        date.parse().unwrap()
    }

    fn days(when: When, today: &str) -> Option<(String, String)> {
        when.days(day(today))
            .map(|(first, last)| (first.to_string(), last.to_string()))
    }

    fn span(first: &str, last: &str) -> Option<(String, String)> {
        Some((first.into(), last.into()))
    }

    #[test]
    fn each_choice_is_its_days() {
        // A Wednesday.
        let today = "2026-12-02";
        check!(days(When::Any, today) == None);
        check!(days(When::Today, today) == span("2026-12-02", "2026-12-02"));
        check!(days(When::Tomorrow, today) == span("2026-12-03", "2026-12-03"));
        check!(days(When::ThisWeekend, today) == span("2026-12-05", "2026-12-06"));
        check!(days(When::ThisWeek, today) == span("2026-11-30", "2026-12-06"));
        check!(days(When::NextWeek, today) == span("2026-12-07", "2026-12-13"));
        check!(days(When::ThisMonth, today) == span("2026-12-01", "2026-12-31"));
        check!(days(When::NextMonth, today) == span("2027-01-01", "2027-01-31"));

        let april = When::from_params("in-month", "2027-04");
        check!(days(april, today) == span("2027-04-01", "2027-04-30"));
        check!(april.label() == "April 2027");
    }

    #[test]
    fn on_a_sunday_the_weekend_is_still_this_one() {
        check!(days(When::ThisWeekend, "2026-12-06") == span("2026-12-05", "2026-12-06"));
        check!(days(When::NextWeek, "2026-12-06") == span("2026-12-07", "2026-12-13"));
    }

    #[test]
    fn a_choice_reads_back_from_its_parameters() {
        for when in When::NAMED {
            check!(When::from_params(when.param(), "") == when);
        }
        let april = When::from_params("in-month", "2027-04");
        let month = april.month().unwrap().param();
        check!(When::from_params(april.param(), &month) == april);

        check!(When::from_params("in-month", "") == When::Any);
        check!(When::from_params("in-month", "April") == When::Any);
        check!(When::from_params("in-month", "2027-13") == When::Any);
        check!(When::from_params("someday", "2027-04") == When::Any);
    }

    #[test]
    fn the_coming_year_is_offered_and_the_month_chosen() {
        let labels = |chosen: Option<Month>| -> Vec<String> {
            Month::offered(day("2026-12-31"), chosen)
                .into_iter()
                .map(Month::label)
                .collect()
        };
        let offered = labels(None);
        check!(offered.len() == 12);
        check!(offered[0] == "December 2026");
        check!(offered[4] == "April 2027");
        check!(offered[11] == "November 2027");

        let later = Month::parse("2028-07");
        check!(labels(later).last().map(String::as_str) == Some("July 2028"));
        check!(labels(Month::parse("2027-04")).len() == 12);
    }
}
