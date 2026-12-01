//! One of an event's sessions, as its page and the forms of it written for
//! machines read it: when it begins and ends, as instants.

use jiff::{SignedDuration, Timestamp, Zoned, tz::TimeZone};

use super::EventInstance;

/// One session of an event: when it begins and when it ends.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Session {
    pub begin: Timestamp,
    pub end: Timestamp,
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

    /// Whether it runs a day or more, and so reads better as a span of dates
    /// than as the time it begins.
    pub fn spans_days(&self) -> bool {
        self.end.duration_since(self.begin) >= SignedDuration::from_hours(24)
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
    zoned(at, zone).strftime("%A, %B %-d, %Y").to_string()
}

/// The time of day of `at`, without its zone's name: "11:30 AM".
fn time_of_day_text(at: &Zoned) -> String {
    at.strftime("%-I:%M %p").to_string()
}

impl Session {
    /// The session on the clocks of the event's `zone` (UTC's for an event
    /// with none), as its page reads it, for what no script rewrites: the
    /// days a session of a day or more spans, "Saturday, November 7, 2027 –
    /// Monday, November 15, 2027"; else its day and its hours, named by the
    /// zone's short name, "Wednesday, November 25, 2026, 11:30 AM – 12:30 PM
    /// EST". As orrery's `session_text` writes it.
    pub fn text(&self, zone: Option<&TimeZone>) -> String {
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
