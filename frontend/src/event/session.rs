//! One of an event's sessions, as its page and the forms of it written for
//! machines read it: when it begins and ends, as instants.
//!
//! A session entered from 12:00 AM to 11:59 PM is all day, and is its days
//! ([`SessionDays`]), the same for every reader: it's written as dates
//! alone, which no reader's zone moves, and as "All day" where another
//! session would give its hours. Orrery keeps the same rule, as the SQL
//! function `session_days` (its core migration 0310).

use jiff::{SignedDuration, Timestamp, Zoned, civil::Date, tz::TimeZone};

use super::EventInstance;
use crate::local_time::{Clocks, TimeFormat, local_days, zoned_time, zoned_time_range};

/// The days an all-day session takes up: from 12:00 AM on the first to
/// 11:59 PM on the last, on the clocks it was entered on.
///
/// Nothing stores that a session is all day, and an event without a venue
/// (held across a region, anywhere, or virtually) keeps no record of the
/// zone it was entered in. The days are still in the two instants: a
/// session is all day when it begins at midnight and ends at 11:59 PM (with
/// any seconds) on some clocks, and those clocks' dates are its days. Real
/// offsets are whole quarter hours, from -10:00 (Hawaii) to +13:45 (the
/// Chatham Islands in summer); the world's others name the same instants as
/// ones in that range a day off, so the range keeps the places people are.
/// The beginning's clocks and the end's may be an hour apart, since the
/// clocks may change during a session that runs for days. A session from
/// midnight to midnight isn't all day: many timed sessions begin at an hour
/// that's midnight somewhere.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SessionDays {
    pub first: Date,
    pub last: Date,
}

impl SessionDays {
    /// The days of a session from `begin` to `end`, if it's all day.
    pub fn of(begin: Timestamp, end: Timestamp) -> Option<SessionDays> {
        let begin_offset = midnight_offset(begin)?;
        let minute_after = Timestamp::from_second(end.as_second().div_euclid(60) * 60 + 60).ok()?;
        let end_offset = midnight_offset(minute_after)?;
        if (begin_offset - end_offset).abs() > 3600 {
            return None;
        }
        let day = |at: Timestamp, offset: i64| -> Option<Date> {
            Some(
                at.checked_add(SignedDuration::from_secs(offset))
                    .ok()?
                    .to_zoned(TimeZone::UTC)
                    .date(),
            )
        };
        let (first, last) = (day(begin, begin_offset)?, day(end, end_offset)?);
        (last >= first).then_some(SessionDays { first, last })
    }

    /// Whether there's more than one.
    pub fn spans_days(&self) -> bool {
        self.last > self.first
    }

    /// The day after the last, where calendars end an all-day entry.
    pub fn after(&self) -> Date {
        self.last.tomorrow().unwrap_or(self.last)
    }
}

/// The UTC offset, in seconds, from -10:00 to +13:45, at which instant `at`
/// is midnight; `None` when it's midnight on no clocks in that range.
fn midnight_offset(at: Timestamp) -> Option<i64> {
    if at.subsec_nanosecond() != 0 {
        return None;
    }
    let offset = (86_400 - at.as_second().rem_euclid(86_400)) % 86_400;
    match offset {
        offset if offset % 900 != 0 => None,
        offset if offset > 49_500 => Some(offset - 86_400),
        offset => Some(offset),
    }
}

/// One session of an event: when it begins and when it ends.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Session {
    pub begin: Timestamp,
    pub end: Timestamp,
}

/// Of an event's `sessions`, earliest first, the one a listing of it from
/// `from` on is about: the first that hasn't ended by then, else the last it
/// held. None for an event that never gave its dates.
pub fn session_from(sessions: &[Session], from: Timestamp) -> Option<&Session> {
    sessions
        .iter()
        .find(|session| session.end >= from)
        .or(sessions.last())
}

impl Session {
    /// The session `instance` saves, or `None` for one whose times can't be
    /// read.
    pub fn of(instance: &EventInstance) -> Option<Session> {
        Some(Session {
            begin: instance.begin.parse().ok()?,
            end: instance.end.parse().ok()?,
        })
    }

    /// The sessions `instances` save, earliest first, leaving out any whose
    /// times can't be read.
    pub fn all(instances: &[EventInstance]) -> Vec<Session> {
        let mut sessions: Vec<Session> = instances.iter().filter_map(Session::of).collect();
        sessions.sort_by_key(|session| session.begin);
        sessions
    }

    /// When it ends, as its organizer gave it: `None` when they gave none. A
    /// date saved with no end ends when it begins, so that it can still be
    /// told when it's over; shown as a span, it would read as one with no
    /// length.
    pub fn given_end(&self) -> Option<Timestamp> {
        (self.end != self.begin).then_some(self.end)
    }

    pub fn is_over(&self, now: Timestamp) -> bool {
        self.end < now
    }

    /// The session saved from `begin` to `end`, as `event_instances` holds
    /// them, or `None` for one whose times can't be read.
    pub fn parse(begin: &str, end: &str) -> Option<Session> {
        Some(Session {
            begin: begin.parse().ok()?,
            end: end.parse().ok()?,
        })
    }

    /// The days it takes up, if it's all day.
    pub fn days(&self) -> Option<SessionDays> {
        SessionDays::of(self.begin, self.end)
    }

    /// Whether it runs a day or more, and so reads better as a span of dates
    /// than as the time it begins: an all-day session of more than one day,
    /// or one held at given hours for a day or more.
    pub fn spans_days(&self) -> bool {
        match self.days() {
            Some(days) => days.spans_days(),
            None => self.end.duration_since(self.begin) >= SignedDuration::from_hours(24),
        }
    }

    /// The day or days it's held, in `format`, one that says no time of day,
    /// as the date line of its page or card says them: an all-day session's
    /// days; the days a session of a day or more spans; else the day it
    /// begins, on `clocks`. [`Session::hours`] says the rest.
    pub fn dates(&self, format: TimeFormat, clocks: Clocks<'_>) -> String {
        match self.days() {
            Some(days) => local_days(days.first, days.last, format),
            None if self.spans_days() => zoned_time_range(
                &self.begin.to_string(),
                &self.end.to_string(),
                format,
                clocks,
            ),
            None => zoned_time(&self.begin.to_string(), format, clocks),
        }
    }

    /// The day it begins, in `format`, one that says no time of day: the
    /// first of an all-day session's days, the same for every reader; else
    /// the day it begins on `clocks`.
    pub fn first_day(&self, format: TimeFormat, clocks: Clocks<'_>) -> String {
        match self.days() {
            Some(days) => local_days(days.first, days.first, format),
            None => zoned_time(&self.begin.to_string(), format, clocks),
        }
    }

    /// When it begins, as a list of events' next dates says it: the first of
    /// an all-day session's days, the same for every reader; else the date
    /// and time it begins on `clocks`.
    pub fn begins(&self, clocks: Clocks<'_>) -> String {
        match self.days() {
            Some(days) => local_days(days.first, days.first, TimeFormat::Date),
            None => zoned_time(&self.begin.to_string(), TimeFormat::DateTime, clocks),
        }
    }

    /// The day it begins in words, on the clocks of the event's `zone` (UTC's
    /// for an event with none), for what no script rewrites: "Sunday,
    /// December 20, 2026", or the first of an all-day session's days.
    pub fn first_day_text(&self, zone: Option<&TimeZone>) -> String {
        match self.days() {
            Some(days) => long_day_text(days.first),
            None => long_date_text(self.begin, zone),
        }
    }

    /// The day it begins, short, on the clocks of the event's `zone` (UTC's
    /// for an event with none), as a shared post names it: "Dec 20".
    pub fn first_day_short(&self, zone: Option<&TimeZone>) -> String {
        let day = match self.days() {
            Some(days) => days.first,
            None => zoned(self.begin, zone).date(),
        };
        day.strftime("%b %-d").to_string()
    }

    /// Its hours, as the line under [`Session::dates`] says them: "All day"
    /// for an all-day session of one day; when it begins, and ends if it was
    /// given an end, on `clocks`, for one within a day; nothing for one over
    /// days, which its dates say.
    pub fn hours(&self, clocks: Clocks<'_>) -> Option<String> {
        if self.spans_days() {
            return None;
        }
        let begin = self.begin.to_string();
        Some(match (self.days(), self.given_end()) {
            (Some(_), _) => "All day".to_owned(),
            (None, Some(end)) => {
                zoned_time_range(&begin, &end.to_string(), TimeFormat::Time, clocks)
            }
            (None, None) => zoned_time(&begin, TimeFormat::Time, clocks),
        })
    }

    /// When it is, on one line, as a list of sessions says it: an all-day
    /// session's days; else when it begins, and ends if it was given an end,
    /// by date for one over days.
    pub fn line(&self, clocks: Clocks<'_>) -> String {
        let begin = self.begin.to_string();
        match (self.days(), self.given_end()) {
            (Some(days), _) => local_days(days.first, days.last, TimeFormat::ShortDate),
            (None, Some(end)) => {
                let format = if self.spans_days() {
                    TimeFormat::ShortDate
                } else {
                    TimeFormat::DateTime
                };
                zoned_time_range(&begin, &end.to_string(), format, clocks)
            }
            (None, None) => zoned_time(&begin, TimeFormat::DateTime, clocks),
        }
    }

    /// When it is, briefly, as a card with little room says it: the days of
    /// an all-day session or of one over days; else when it begins.
    pub fn brief(&self, clocks: Clocks<'_>) -> String {
        match self.days() {
            Some(_) => self.dates(TimeFormat::ShortDate, clocks),
            None if self.spans_days() => self.dates(TimeFormat::ShortDate, clocks),
            None => zoned_time(&self.begin.to_string(), TimeFormat::DateTime, clocks),
        }
    }
}

/// Instant `at` on the clocks of `zone`, UTC's for an event with none.
fn zoned(at: Timestamp, zone: Option<&TimeZone>) -> Zoned {
    at.to_zoned(zone.cloned().unwrap_or(TimeZone::UTC))
}

/// Instant `at` in ISO 8601, on the clocks of the event's `zone` (UTC's for
/// an event with none): "2026-11-25T11:30:00-05:00".
pub fn iso_time(at: Timestamp, zone: Option<&TimeZone>) -> String {
    zoned(at, zone).strftime("%Y-%m-%dT%H:%M:%S%:z").to_string()
}

/// The day of instant `at`, spelled out, on the clocks of the event's
/// `zone`: "Wednesday, November 25, 2026".
pub fn long_date_text(at: Timestamp, zone: Option<&TimeZone>) -> String {
    long_day_text(zoned(at, zone).date())
}

/// `day` in words: "Sunday, December 20, 2026".
fn long_day_text(day: Date) -> String {
    day.strftime("%A, %B %-d, %Y").to_string()
}

/// The time of day of `at`, without its zone's name: "11:30 AM".
fn time_of_day_text(at: &Zoned) -> String {
    at.strftime("%-I:%M %p").to_string()
}

impl Session {
    /// The session on the clocks of the event's `zone` (UTC's for an event
    /// with none), as its page reads it, for what no script rewrites: an
    /// all-day session's days, "Sunday, December 20, 2026, all day"; the
    /// days a session of a day or more spans, "Saturday, November 7, 2027 –
    /// Monday, November 15, 2027"; else its day and its hours, named by the
    /// zone's short name, "Wednesday, November 25, 2026, 11:30 AM – 12:30 PM
    /// EST". As orrery's `session_text` writes it.
    pub fn text(&self, zone: Option<&TimeZone>) -> String {
        if let Some(days) = self.days() {
            return if days.spans_days() {
                format!(
                    "{} – {}",
                    long_day_text(days.first),
                    long_day_text(days.last)
                )
            } else {
                format!("{}, all day", long_day_text(days.first))
            };
        }

        let begin = zoned(self.begin, zone);
        let begin_day = long_date_text(self.begin, zone);
        if self.spans_days() {
            return format!("{begin_day} – {}", long_date_text(self.end, zone));
        }

        let begin_zone = begin.strftime("%Z").to_string();
        let Some(end) = self.given_end() else {
            return format!("{begin_day}, {} {begin_zone}", time_of_day_text(&begin));
        };
        let end = zoned(end, zone);
        let end_zone = end.strftime("%Z").to_string();
        if begin_zone == end_zone {
            format!(
                "{begin_day}, {} – {} {end_zone}",
                time_of_day_text(&begin),
                time_of_day_text(&end)
            )
        } else {
            // The clocks change during it.
            format!(
                "{begin_day}, {} {begin_zone} – {} {end_zone}",
                time_of_day_text(&begin),
                time_of_day_text(&end)
            )
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use assert2::check;

    use super::*;

    pub(crate) fn at(instant: &str) -> Timestamp {
        instant.parse().unwrap()
    }

    pub(crate) fn session(begin: &str, end: &str) -> Session {
        Session {
            begin: at(begin),
            end: at(end),
        }
    }

    #[test]
    fn a_session_saved_without_an_end_gives_none() {
        let talk = session("2026-11-25T16:30:00Z", "2026-11-25T16:30:00Z");
        check!(talk.given_end() == None);

        let hike = session("2026-11-25T16:30:00Z", "2026-11-25T17:30:00Z");
        check!(hike.given_end() == Some(at("2026-11-25T17:30:00Z")));
    }

    #[test]
    fn a_session_of_a_day_or_more_spans_days() {
        check!(!session("2026-11-25T16:30:00Z", "2026-11-26T16:29:59Z").spans_days());
        check!(session("2026-11-25T16:30:00Z", "2026-11-26T16:30:00Z").spans_days());
    }

    #[test]
    fn a_session_is_written_on_the_events_own_clocks() {
        let new_york = TimeZone::get("America/New_York").unwrap();
        let zone = Some(&new_york);
        let hike = session("2026-11-25T16:30:00Z", "2026-11-25T17:30:00Z");
        check!(hike.text(zone) == "Wednesday, November 25, 2026, 11:30 AM – 12:30 PM EST");
        check!(iso_time(hike.begin, zone) == "2026-11-25T11:30:00-05:00");

        // Without a zone, an online event's, on UTC's clocks.
        check!(hike.text(None) == "Wednesday, November 25, 2026, 4:30 PM – 5:30 PM UTC");
        check!(iso_time(hike.begin, None) == "2026-11-25T16:30:00+00:00");

        let no_end = session("2026-11-25T16:30:00Z", "2026-11-25T16:30:00Z");
        check!(no_end.text(zone) == "Wednesday, November 25, 2026, 11:30 AM EST");

        let night_the_clocks_change = session("2026-11-01T05:00:00Z", "2026-11-01T07:00:00Z");
        check!(
            night_the_clocks_change.text(zone)
                == "Sunday, November 1, 2026, 1:00 AM EDT – 2:00 AM EST"
        );

        let week = session("2027-11-07T05:00:00Z", "2027-11-15T05:00:00Z");
        check!(week.text(zone) == "Sunday, November 7, 2027 – Monday, November 15, 2027");
    }

    /// The days the rule finds in a session from `begin` to `end`.
    fn days_of(begin: &str, end: &str) -> Option<(String, String)> {
        SessionDays::of(at(begin), at(end))
            .map(|days| (days.first.to_string(), days.last.to_string()))
    }

    /// As orrery's `session_days` finds them (its src/common.rs tests).
    #[test]
    fn a_session_from_midnight_to_1159_pm_is_all_day_on_the_clocks_it_was_entered_on() {
        let days = |first: &str, last: &str| Some((first.to_owned(), last.to_owned()));

        // Sunday in New York, whatever zone it's read in.
        check!(
            days_of("2026-12-20T05:00:00Z", "2026-12-21T04:59:00Z")
                == days("2026-12-20", "2026-12-20")
        );
        check!(
            days_of("2026-12-20T05:00:00Z", "2026-12-21T04:59:59Z")
                == days("2026-12-20", "2026-12-20")
        );
        // A week in Sydney, and a day in Hawaii (not Kiribati).
        check!(
            days_of("2027-11-04T13:00:00Z", "2027-11-14T12:59:00Z")
                == days("2027-11-05", "2027-11-14")
        );
        check!(
            days_of("2026-12-20T10:00:00Z", "2026-12-21T09:59:00Z")
                == days("2026-12-20", "2026-12-20")
        );
        // Through the night the clocks go forward in New York.
        check!(
            days_of("2026-03-01T05:00:00Z", "2026-03-31T03:59:00Z")
                == days("2026-03-01", "2026-03-30")
        );
        // On UTC's own clocks, and on the Chatham Islands' in summer.
        check!(
            days_of("2026-12-20T00:00:00Z", "2026-12-20T23:59:00Z")
                == days("2026-12-20", "2026-12-20")
        );
        check!(
            days_of("2026-12-19T10:15:00Z", "2026-12-20T10:14:00Z")
                == days("2026-12-20", "2026-12-20")
        );

        // Hours, not days: from midnight to midnight, a timed session, one
        // with no end, an hour from midnight, and one beginning a fraction of
        // a second after midnight.
        check!(days_of("2026-12-20T05:00:00Z", "2026-12-21T05:00:00Z") == None);
        check!(days_of("2026-12-20T14:00:00Z", "2026-12-20T15:00:00Z") == None);
        check!(days_of("2026-12-20T05:00:00Z", "2026-12-20T05:00:00Z") == None);
        check!(days_of("2026-12-20T05:00:00Z", "2026-12-20T05:59:00Z") == None);
        check!(days_of("2026-12-20T05:00:00.5Z", "2026-12-21T04:59:00Z") == None);
    }

    #[test]
    fn an_all_day_session_is_its_days_for_every_reader() {
        let new_york = TimeZone::get("America/New_York").unwrap();
        let clocks = Clocks::of(Some(&new_york));
        let sunday = session("2026-12-20T05:00:00Z", "2026-12-21T04:59:00Z");

        // Dates alone, with no zone, which the browser writes as they are.
        check!(
            sunday.dates(TimeFormat::LongDate, clocks)
                == r#"<time datetime="2026-12-20" data-format="long-date">Sunday, December 20, 2026</time>"#
        );
        check!(sunday.hours(clocks) == Some("All day".to_owned()));
        check!(
            sunday.line(clocks)
                == r#"<time datetime="2026-12-20" data-format="short-date">Dec 20, 2026</time>"#
        );
        check!(sunday.brief(clocks) == sunday.line(clocks));
        check!(
            sunday.begins(clocks)
                == r#"<time datetime="2026-12-20" data-format="date">December 20, 2026</time>"#
        );
        check!(sunday.text(Some(&new_york)) == "Sunday, December 20, 2026, all day");
        // A day in Sydney began on the day before in UTC.
        let sydney = session("2026-12-19T13:00:00Z", "2026-12-20T12:59:00Z");
        check!(sydney.first_day_text(None) == "Sunday, December 20, 2026");
        check!(sydney.first_day_short(None) == "Dec 20");
        // A session of hours is on its zone's day.
        let evening = session("2026-12-20T03:00:00Z", "2026-12-20T04:00:00Z");
        check!(evening.first_day_short(Some(&new_york)) == "Dec 19");
        check!(evening.first_day_short(None) == "Dec 20");
        check!(!sunday.spans_days());

        let weekend = session("2026-12-19T05:00:00Z", "2026-12-21T04:59:00Z");
        check!(weekend.spans_days());
        check!(
            weekend.dates(TimeFormat::LongDate, Clocks::Viewer)
                == r#"<time datetime="2026-12-19" data-end="2026-12-20" data-format="long-date">Saturday, December 19, 2026 &ndash; Sunday, December 20, 2026</time>"#
        );
        check!(weekend.hours(Clocks::Viewer) == None);
        check!(weekend.text(None) == "Saturday, December 19, 2026 – Sunday, December 20, 2026");
    }

    #[test]
    fn a_session_of_some_hours_has_its_day_and_its_hours() {
        let new_york = TimeZone::get("America/New_York").unwrap();
        let clocks = Clocks::of(Some(&new_york));
        let hike = session("2026-11-25T16:30:00Z", "2026-11-25T17:30:00Z");
        let (begin, end) = (hike.begin.to_string(), hike.end.to_string());
        check!(hike.days() == None);
        check!(
            hike.dates(TimeFormat::LongDate, clocks)
                == zoned_time(&begin, TimeFormat::LongDate, clocks)
        );
        check!(
            hike.hours(clocks) == Some(zoned_time_range(&begin, &end, TimeFormat::Time, clocks))
        );
        let no_end = session("2026-11-25T16:30:00Z", "2026-11-25T16:30:00Z");
        check!(no_end.hours(clocks) == Some(zoned_time(&begin, TimeFormat::Time, clocks)));
        check!(hike.line(clocks) == zoned_time_range(&begin, &end, TimeFormat::DateTime, clocks));
        check!(hike.brief(clocks) == zoned_time(&begin, TimeFormat::DateTime, clocks));

        let week = session("2027-11-07T15:00:00Z", "2027-11-15T22:00:00Z");
        let (begin, end) = (week.begin.to_string(), week.end.to_string());
        check!(
            week.dates(TimeFormat::LongDate, clocks)
                == zoned_time_range(&begin, &end, TimeFormat::LongDate, clocks)
        );
        check!(week.hours(clocks) == None);
        check!(week.line(clocks) == zoned_time_range(&begin, &end, TimeFormat::ShortDate, clocks));
    }

    #[test]
    fn sessions_come_earliest_first() {
        let instances = [
            EventInstance {
                begin: at("2026-12-02T16:30:00Z").into(),
                end: at("2026-12-02T17:30:00Z").into(),
            },
            EventInstance {
                begin: at("2026-11-25T16:30:00Z").into(),
                end: at("2026-11-25T17:30:00Z").into(),
            },
        ];

        let sessions = Session::all(&instances);
        check!(sessions.len() == 2);
        check!(sessions[0].begin == at("2026-11-25T16:30:00Z"));
    }
}
