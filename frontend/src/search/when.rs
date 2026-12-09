//! When the Event Finder's visitor wants events, as orrery's
//! `src/finder/when.rs`: any time, one of the spans of days people ask for
//! ("today", "this weekend"), a month, or the days they choose. The spans
//! are told by name, not by date, so that a link to "this weekend" goes on
//! meaning the weekend to come. Weeks run from Monday to Sunday.

use jiff::{ToSpan, civil::Date};

/// What `when` is for the days chosen.
pub const DATES: &str = "dates";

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

    /// The days from the first to the last, both included, that they
    /// choose ("Custom dates").
    Between(Date, Date),
}

impl When {
    /// The choices that need nothing more said, soonest first.
    const NAMED: [When; 8] = [
        When::Any,
        When::Today,
        When::Tomorrow,
        When::ThisWeekend,
        When::ThisWeek,
        When::NextWeek,
        When::ThisMonth,
        When::NextMonth,
    ];

    /// Those the form always offers (Darlene's Event Finder simplification,
    /// Dec 2026), besides the days chosen. The rest are for addresses.
    const OFFERED: [When; 4] = [When::Any, When::Today, When::ThisWeekend, When::ThisMonth];

    /// The choices to offer besides the days chosen: the usual ones, and
    /// `chosen`, if it's another named one or a month, so that the form
    /// shows what was asked for.
    pub fn offered(chosen: When) -> Vec<When> {
        let mut offered: Vec<When> = When::NAMED
            .into_iter()
            .filter(|when| When::OFFERED.contains(when) || *when == chosen)
            .collect();
        if let When::In(_) = chosen {
            offered.push(chosen);
        }
        offered
    }

    /// The choice an address makes: one of the named ones, a month, or the
    /// days chosen. One that's none of those is no choice. An address can
    /// also spell a month as `when=in-month` with the month in `month`. The
    /// days chosen are `when=dates`, from the day in `from` to the one in
    /// `to`, either way round; with only one of them, that day.
    pub fn from_params(when: &str, month: &str, from: &str, to: &str) -> When {
        if when == DATES {
            return match (day(from), day(to)) {
                (Some(from), Some(to)) => When::Between(from.min(to), from.max(to)),
                (Some(day), None) | (None, Some(day)) => When::Between(day, day),
                (None, None) => When::Any,
            };
        }
        let when = if when == "in-month" { month } else { when };
        When::NAMED
            .into_iter()
            .find(|named| named.param() == when)
            .or_else(|| Month::parse(when).map(When::In))
            .unwrap_or_default()
    }

    /// The days chosen, as `from` and `to` spell them, if they're chosen.
    pub fn chosen_days(self) -> Option<(String, String)> {
        match self {
            When::Between(first, last) => Some((first.to_string(), last.to_string())),
            _ => None,
        }
    }

    pub fn param(self) -> String {
        match self {
            When::Any => "any".into(),
            When::Today => "today".into(),
            When::Tomorrow => "tomorrow".into(),
            When::ThisWeekend => "this-weekend".into(),
            When::ThisWeek => "this-week".into(),
            When::NextWeek => "next-week".into(),
            When::ThisMonth => "this-month".into(),
            When::NextMonth => "next-month".into(),
            When::In(month) => month.param(),
            When::Between(..) => DATES.into(),
        }
    }

    pub fn label(self) -> String {
        match self {
            When::Any => "Upcoming events".into(),
            When::Today => "Today".into(),
            When::Tomorrow => "Tomorrow".into(),
            When::ThisWeekend => "This weekend".into(),
            When::ThisWeek => "This week".into(),
            When::NextWeek => "Next week".into(),
            When::ThisMonth => "This month".into(),
            When::NextMonth => "Next month".into(),
            When::In(month) => month.label(),
            When::Between(first, last) => days_label(first, last),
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
            When::Between(first, last) => Some((first, last)),
        }
    }
}

/// The day "YYYY-MM-DD" names, of the years a finder could be asked for.
fn day(text: &str) -> Option<Date> {
    text.trim()
        .parse::<Date>()
        .ok()
        .filter(|day| (2000..3000).contains(&day.year()))
}

/// The days from `first` to `last` in words: "Apr 3, 2027", "Apr 3 – 10,
/// 2027", "Apr 28 – May 2, 2027" or "Dec 28, 2026 – Jan 4, 2027".
fn days_label(first: Date, last: Date) -> String {
    if first == last {
        first.strftime("%b %-d, %Y").to_string()
    } else if first.year() != last.year() {
        format!(
            "{} – {}",
            first.strftime("%b %-d, %Y"),
            last.strftime("%b %-d, %Y")
        )
    } else if first.month() != last.month() {
        format!(
            "{} – {}",
            first.strftime("%b %-d"),
            last.strftime("%b %-d, %Y")
        )
    } else {
        format!(
            "{} – {}",
            first.strftime("%b %-d"),
            last.strftime("%-d, %Y")
        )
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

    fn after(self, months: i32) -> Month {
        Month(self.0 + months.months())
    }

    fn days(self) -> (Date, Date) {
        (self.0, self.0.last_of_month())
    }

    /// "YYYY-MM"
    fn param(self) -> String {
        self.0.strftime("%Y-%m").to_string()
    }

    fn label(self) -> String {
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

    /// What an address with only `when` and `month` asks.
    fn asked(when: &str, month: &str) -> When {
        When::from_params(when, month, "", "")
    }

    #[test]
    fn each_choice_is_its_days() {
        // A Wednesday.
        let today = "2026-12-02";
        check!(days(When::Any, today) == None);
        check!(When::Any.label() == "Upcoming events");
        check!(days(When::Today, today) == span("2026-12-02", "2026-12-02"));
        check!(days(When::Tomorrow, today) == span("2026-12-03", "2026-12-03"));
        check!(days(When::ThisWeekend, today) == span("2026-12-05", "2026-12-06"));
        check!(days(When::ThisWeek, today) == span("2026-11-30", "2026-12-06"));
        check!(days(When::NextWeek, today) == span("2026-12-07", "2026-12-13"));
        check!(days(When::ThisMonth, today) == span("2026-12-01", "2026-12-31"));
        check!(days(When::NextMonth, today) == span("2027-01-01", "2027-01-31"));

        let april = asked("in-month", "2027-04");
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
            check!(asked(&when.param(), "") == when);
        }
        let april = asked("2027-04", "");
        check!(april.label() == "April 2027");
        check!(april.param() == "2027-04");
        check!(asked("in-month", "2027-04") == april);

        check!(asked("in-month", "") == When::Any);
        check!(asked("in-month", "April") == When::Any);
        check!(asked("2027-13", "") == When::Any);
        check!(asked("someday", "2027-04") == When::Any);
    }

    #[test]
    fn the_days_chosen_are_from_the_first_to_the_last() {
        let today = "2026-12-02";
        let chosen = When::from_params("dates", "", "2027-04-10", "2027-04-03");
        check!(days(chosen, today) == span("2027-04-03", "2027-04-10"));
        check!(chosen.param() == "dates");
        check!(chosen.chosen_days() == Some(("2027-04-03".into(), "2027-04-10".into())));
        check!(chosen.label() == "Apr 3 – 10, 2027");

        let one = When::from_params("dates", "", "", "2027-04-03");
        check!(days(one, today) == span("2027-04-03", "2027-04-03"));
        check!(one.label() == "Apr 3, 2027");

        check!(When::from_params("dates", "", "", "") == When::Any);
        check!(When::from_params("dates", "", "someday", "1066-10-14") == When::Any);
        check!(When::from_params("today", "", "2027-04-03", "") == When::Today);

        let across = When::from_params("dates", "", "2026-12-28", "2027-01-04");
        check!(across.label() == "Dec 28, 2026 – Jan 4, 2027");
        let months = When::from_params("dates", "", "2027-04-28", "2027-05-02");
        check!(months.label() == "Apr 28 – May 2, 2027");
    }

    #[test]
    fn few_choices_are_offered_and_the_one_chosen() {
        let usual = vec![When::Any, When::Today, When::ThisWeekend, When::ThisMonth];
        check!(When::offered(When::Any) == usual);
        check!(When::offered(When::ThisMonth) == usual);

        let with_tomorrow = vec![
            When::Any,
            When::Today,
            When::Tomorrow,
            When::ThisWeekend,
            When::ThisMonth,
        ];
        check!(When::offered(When::Tomorrow) == with_tomorrow);

        let april = asked("in-month", "2027-04");
        let mut with_april = usual.clone();
        with_april.push(april);
        check!(When::offered(april) == with_april);

        let chosen = When::from_params("dates", "", "2027-04-03", "2027-04-10");
        check!(When::offered(chosen) == usual);
    }
}
