//! The events a page relates to what it's about ([`super::linked::Related`]):
//! those part of an event, on its page, and those people take part in a
//! project at, on the project's, as orrery's `detail::events` finds them;
//! and when an event is over.

use std::collections::HashMap;

use anyhow::Error;
use common::{shared::db, timestring::TimeString};
use jiff::Timestamp;
use ulid::Ulid;

use crate::event::{
    EventInstance,
    session::{Session, session_from},
};

/// How the events listed name what the page is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Naming {
    /// As the larger event they're part of (`part_of`).
    PartOf,
    /// As a project people take part in them through (`projects`).
    Projects,
}

impl Naming {
    fn key(self) -> &'static str {
        match self {
            Naming::PartOf => "part_of",
            Naming::Projects => "projects",
        }
    }
}

/// An event a page links: its name, its page, and its sessions, which say
/// whether it's over.
#[derive(Debug, Clone, PartialEq)]
pub struct ListedEvent {
    pub name: String,

    /// The address of its page.
    pub path: String,

    /// Its sessions, earliest first.
    pub sessions: Vec<Session>,
}

impl ListedEvent {
    /// The session listings take it by at `now`: the one under way or next,
    /// else the last it held.
    pub fn session(&self, now: Timestamp) -> Option<&Session> {
        session_from(&self.sessions, now)
    }
}

/// Whether an event with `sessions` (earliest first) is still to come or
/// under way at `now`: the session listings take it by hasn't ended, or it
/// never gave its dates.
pub fn is_on(sessions: &[Session], now: Timestamp) -> bool {
    session_from(sessions, now).is_none_or(|session| session.end >= now)
}

/// The published events naming `target` as `naming` says, in no order
/// ([`coming`] orders them).
pub async fn naming(target: Ulid, naming: Naming) -> Result<Vec<ListedEvent>, Error> {
    let target = target.to_string();
    let naming = naming.key();
    let rows = sqlx::query!(
        r#"SELECT ev.event_id AS "event_id!", ev.name, e.slug AS "slug!"
           FROM events ev
           JOIN entities e ON e.kind = 'Event' AND e.target = ev.event_id
           WHERE e.publish = 1
             AND ((?2 = 'part_of' AND ev.part_of = ?1)
               OR (?2 = 'projects' AND ev.event_id IN
                     (SELECT event_id FROM event_projects WHERE project_id = ?1)))"#,
        target,
        naming
    )
    .fetch_all(db())
    .await?;
    if rows.is_empty() {
        return Ok(Vec::new());
    }

    let ids = serde_json::to_string(&rows.iter().map(|row| &row.event_id).collect::<Vec<_>>())?;
    let mut sessions: HashMap<String, Vec<Session>> = HashMap::new();
    for row in sqlx::query!(
        r#"SELECT event_id, "begin", "end" FROM event_instances
           WHERE event_id IN (SELECT value FROM json_each(?))
           ORDER BY "begin""#,
        ids
    )
    .fetch_all(db())
    .await?
    {
        let instance = EventInstance {
            begin: TimeString::try_from(row.begin)?,
            end: TimeString::try_from(row.end)?,
        };
        if let Some(session) = Session::of(&instance) {
            sessions.entry(row.event_id).or_default().push(session);
        }
    }

    Ok(rows
        .into_iter()
        .map(|row| ListedEvent {
            sessions: sessions.remove(&row.event_id).unwrap_or_default(),
            name: row.name,
            path: crate::event::detail::path(&row.slug),
        })
        .collect())
}

/// Those of `events` still to come or under way at `now`, soonest first,
/// those that never gave their dates last; those that are over are left
/// out, as orrery's `coming` leaves them.
pub fn coming(events: &[ListedEvent], now: Timestamp) -> Vec<&ListedEvent> {
    let mut coming: Vec<&ListedEvent> = events
        .iter()
        .filter(|event| is_on(&event.sessions, now))
        .collect();
    coming.sort_by_key(|event| {
        let begin = event.session(now).map(|session| session.begin);
        (begin.is_none(), begin)
    });
    coming
}

#[cfg(test)]
pub mod tests {
    use assert2::check;

    use super::*;

    pub fn at(text: &str) -> Timestamp {
        text.parse().unwrap()
    }

    /// An event on `day` in November 2026, or never dated.
    pub fn listed(name: &str, day: Option<u32>) -> ListedEvent {
        ListedEvent {
            name: name.into(),
            path: format!("/events/{}", name.to_lowercase().replace(' ', "-")),
            sessions: day
                .map(|day| Session {
                    begin: at(&format!("2026-11-{day:02}T16:00:00Z")),
                    end: at(&format!("2026-11-{day:02}T17:00:00Z")),
                })
                .into_iter()
                .collect(),
        }
    }

    #[test]
    fn those_to_come_go_soonest_first_undated_last_and_those_over_not_at_all() {
        let events = vec![
            listed("Undated", None),
            listed("Later", Some(30)),
            listed("Long Ago", Some(2)),
            listed("Soon", Some(26)),
            listed("Lately", Some(20)),
        ];
        let names: Vec<&str> = coming(&events, at("2026-11-24T12:00:00Z"))
            .iter()
            .map(|event| event.name.as_str())
            .collect();
        check!(names == ["Soon", "Later", "Undated"]);
    }

    #[test]
    fn an_event_is_on_until_its_last_session_ends() {
        let event = listed("Soon", Some(26));
        check!(is_on(&event.sessions, at("2026-11-26T16:59:59Z")));
        check!(is_on(&event.sessions, at("2026-11-26T17:00:00Z")));
        check!(!is_on(&event.sessions, at("2026-11-26T17:00:01Z")));
        check!(is_on(&[], at("2099-01-01T00:00:00Z")));
    }
}
