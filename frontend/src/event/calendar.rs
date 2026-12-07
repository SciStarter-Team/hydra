//! Adding one of an event's sessions to a visitor's calendar: links that
//! open Google Calendar or Outlook with it filled in, and an iCalendar file
//! for any other calendar. Orrery's event page offers the same three
//! (`src/event/calendar.rs`).

use jiff::{Timestamp, civil::Date, tz::TimeZone};
use urlencoding::encode;

use super::session::Session;

/// When an entry is, as calendars take it.
enum Period {
    /// An all-day session's days, from the first up to, not including,
    /// `after`, as calendars end all-day entries.
    Days { first: Date, after: Date },

    /// From one moment to another.
    Moments { begin: Timestamp, end: Timestamp },
}

/// One session as a calendar entry.
pub struct CalendarEntry<'a> {
    pub title: &'a str,
    pub session: &'a Session,

    /// Where it's held, on one line; empty when it isn't anywhere.
    pub location: &'a str,

    /// The event's page, which the entry links back to.
    pub page: &'a str,
}

impl CalendarEntry<'_> {
    /// When it is: an all-day session's days; else from when it begins to
    /// its given end, or, for a session whose organizer gave none, to when
    /// it begins.
    fn period(&self) -> Period {
        match self.session.days() {
            Some(days) => Period::Days {
                first: days.first,
                after: days.after(),
            },
            None => Period::Moments {
                begin: self.session.begin,
                end: self.session.given_end().unwrap_or(self.session.begin),
            },
        }
    }

    /// Opens Google Calendar's new event form with it filled in.
    pub fn google(&self) -> String {
        let dates = match self.period() {
            Period::Days { first, after } => format!("{}/{}", basic_date(first), basic_date(after)),
            Period::Moments { begin, end } => format!("{}/{}", basic_utc(begin), basic_utc(end)),
        };
        format!(
            "https://calendar.google.com/calendar/render?action=TEMPLATE&text={}&dates={dates}&details={}&location={}",
            encode(self.title),
            encode(self.page),
            encode(self.location),
        )
    }

    /// Opens Outlook's new event form with it filled in.
    pub fn outlook(&self) -> String {
        let period = match self.period() {
            Period::Days { first, after } => format!("startdt={first}&enddt={after}&allday=true"),
            Period::Moments { begin, end } => format!(
                "startdt={}&enddt={}",
                encode(&rfc3339(begin)),
                encode(&rfc3339(end))
            ),
        };
        format!(
            "https://outlook.live.com/calendar/0/deeplink/compose?path=%2Fcalendar%2Faction%2Fcompose&rru=addevent&subject={}&{period}&body={}&location={}",
            encode(self.title),
            encode(self.page),
            encode(self.location),
        )
    }

    /// The entry as an iCalendar file (RFC 5545). `uid` names it for good,
    /// so that adding it again updates the one already added.
    pub fn ics(&self, uid: &str, now: Timestamp) -> String {
        let (start, end) = match self.period() {
            Period::Days { first, after } => (
                format!("DTSTART;VALUE=DATE:{}", basic_date(first)),
                format!("DTEND;VALUE=DATE:{}", basic_date(after)),
            ),
            Period::Moments { begin, end } => (
                format!("DTSTART:{}", basic_utc(begin)),
                format!("DTEND:{}", basic_utc(end)),
            ),
        };
        let lines = [
            "BEGIN:VCALENDAR".to_string(),
            "VERSION:2.0".to_string(),
            "PRODID:-//SciStarter//Events//EN".to_string(),
            "BEGIN:VEVENT".to_string(),
            format!("UID:{}", text(uid)),
            format!("DTSTAMP:{}", basic_utc(now)),
            start,
            end,
            format!("SUMMARY:{}", text(self.title)),
            format!("LOCATION:{}", text(self.location)),
            format!("DESCRIPTION:{}", text(self.page)),
            format!("URL:{}", self.page),
            "END:VEVENT".to_string(),
            "END:VCALENDAR".to_string(),
        ];

        lines.iter().map(|line| fold(line)).collect()
    }
}

/// A moment as calendars write it in UTC: 20261125T163000Z.
fn basic_utc(at: Timestamp) -> String {
    at.to_zoned(TimeZone::UTC)
        .strftime("%Y%m%dT%H%M%SZ")
        .to_string()
}

/// A day as calendars write it: 20261220.
fn basic_date(day: Date) -> String {
    day.strftime("%Y%m%d").to_string()
}

/// A moment in RFC 3339, in UTC with a numeric offset, as Outlook's link
/// takes it: 2026-11-25T16:30:00+00:00.
fn rfc3339(at: Timestamp) -> String {
    at.to_zoned(TimeZone::UTC)
        .strftime("%Y-%m-%dT%H:%M:%S%:z")
        .to_string()
}

/// `value` as an iCalendar TEXT value, its special characters escaped.
fn text(value: &str) -> String {
    let mut escaped = String::with_capacity(value.len());
    for c in value.chars() {
        match c {
            '\\' => escaped.push_str("\\\\"),
            ';' => escaped.push_str("\\;"),
            ',' => escaped.push_str("\\,"),
            '\n' => escaped.push_str("\\n"),
            '\r' => {}
            c => escaped.push(c),
        }
    }
    escaped
}

/// A content line, ended with CRLF and folded so that no line runs past 75
/// octets, as iCalendar requires; a fold never splits a character.
fn fold(line: &str) -> String {
    let mut folded = String::with_capacity(line.len() + 8);
    let mut width = 0;
    for c in line.chars() {
        if width + c.len_utf8() > 75 {
            folded.push_str("\r\n ");
            width = 1;
        }
        folded.push(c);
        width += c.len_utf8();
    }
    folded.push_str("\r\n");
    folded
}

#[cfg(test)]
mod tests {
    use assert2::check;

    use super::*;
    use crate::event::session::tests::{at, session};

    fn hike() -> Session {
        session("2026-11-25T16:30:00Z", "2026-11-25T17:30:00Z")
    }

    #[test]
    fn google_and_outlook_get_the_session_filled_in() {
        let session = hike();
        let entry = CalendarEntry {
            title: "Beach Hike: Citizen Science",
            session: &session,
            location: "Wildwood State Park, Calverton",
            page: "https://scistarter.org/events/beach-hike",
        };

        check!(
            entry.google()
                == "https://calendar.google.com/calendar/render?action=TEMPLATE&text=Beach%20Hike%3A%20Citizen%20Science&dates=20261125T163000Z/20261125T173000Z&details=https%3A%2F%2Fscistarter.org%2Fevents%2Fbeach-hike&location=Wildwood%20State%20Park%2C%20Calverton"
        );
        check!(entry.outlook().contains(
            "&startdt=2026-11-25T16%3A30%3A00%2B00%3A00&enddt=2026-11-25T17%3A30%3A00%2B00%3A00"
        ));
    }

    #[test]
    fn an_ics_file_escapes_its_text_and_folds_long_lines() {
        let session = hike();
        let title =
            "Beach Hike; litter, wildlife, and a very long title that runs on past the line";
        let entry = CalendarEntry {
            title,
            session: &session,
            location: "",
            page: "https://scistarter.org/events/beach-hike",
        };
        let ics = entry.ics("beach-hike-0@scistarter.org", at("2026-11-24T12:00:00Z"));

        check!(ics.starts_with("BEGIN:VCALENDAR\r\n"));
        check!(ics.ends_with("END:VCALENDAR\r\n"));
        check!(ics.contains("DTSTART:20261125T163000Z\r\n"));
        check!(
            ics.lines()
                .all(|line| line.trim_end_matches('\r').len() <= 75)
        );

        let unfolded = ics.replace("\r\n ", "");
        check!(unfolded.contains(
            "SUMMARY:Beach Hike\\; litter\\, wildlife\\, and a very long title that runs on past the line\r\n"
        ));
    }

    #[test]
    fn an_all_day_session_is_entered_as_its_days() {
        // Midnight to 11:59 PM on December 20 in New York.
        let session = session("2026-12-20T05:00:00Z", "2026-12-21T04:59:00Z");
        let entry = CalendarEntry {
            title: "Bird Count",
            session: &session,
            location: "",
            page: "https://scistarter.org/events/bird-count",
        };

        check!(entry.google().contains("&dates=20261220/20261221&"));
        check!(
            entry
                .outlook()
                .contains("&startdt=2026-12-20&enddt=2026-12-21&allday=true&")
        );
        let ics = entry.ics("bird-count-0@scistarter.org", at("2026-12-01T12:00:00Z"));
        check!(ics.contains("\r\nDTSTART;VALUE=DATE:20261220\r\nDTEND;VALUE=DATE:20261221\r\n"));
    }

    #[test]
    fn a_session_without_an_end_ends_when_it_begins() {
        let session = session("2026-11-25T16:30:00Z", "2026-11-25T16:30:00Z");
        let entry = CalendarEntry {
            title: "Talk",
            session: &session,
            location: "",
            page: "https://scistarter.org/events/talk",
        };

        check!(
            entry
                .google()
                .contains("&dates=20261125T163000Z/20261125T163000Z&")
        );
    }
}
