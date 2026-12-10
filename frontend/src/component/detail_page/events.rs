//! The events a page lists as belonging with what it's about ([`EventList`]):
//! those part of an event, on its page ("Events in …"), and those people
//! take part in a project at, on the project's ("Events with …"), as
//! orrery's `detail::events` lists them.

use std::collections::HashMap;

use anyhow::Error;
use common::{shared::db, timestring::TimeString};
use jiff::{Timestamp, tz::TimeZone};
use sailfish::TemplateOnce;
use ulid::Ulid;

use crate::{
    component::detail_page::markdown::site_link,
    event::{
        EventInstance,
        detail::{Place, StoredPlace},
        session::{Session, session_from},
        zone::EventVenue,
    },
    local_time::Clocks,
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

/// An event as a page lists it: a row that's one link, saying when it is,
/// its name, and where it's held.
#[derive(Debug, Clone, PartialEq)]
pub struct ListedEvent {
    pub name: String,

    /// The address of its page.
    pub path: String,

    /// The zone of its venue, whose clocks its times are told on; None
    /// tells them on the reader's.
    pub zone: Option<TimeZone>,

    pub place: Place,

    /// Its sessions, earliest first.
    pub sessions: Vec<Session>,
}

impl ListedEvent {
    /// The session the list is about at `now`: the one under way or next,
    /// else the last it held.
    pub fn session(&self, now: Timestamp) -> Option<&Session> {
        session_from(&self.sessions, now)
    }

    /// When that session is, briefly, in its own zone, as HTML.
    pub fn when(&self, now: Timestamp) -> Option<String> {
        self.session(now)
            .map(|session| session.brief(Clocks::of(self.zone.as_ref())))
    }

    /// Whether it's to come or under way at `now`, or never gave its dates.
    fn ahead(&self, now: Timestamp) -> bool {
        self.session(now).is_none_or(|session| session.end >= now)
    }
}

/// The published events that name `target` as `naming` says, as a page
/// lists them, in no order ([`by_time`] orders them).
pub async fn naming(target: Ulid, naming: Naming) -> Result<Vec<ListedEvent>, Error> {
    let target = target.to_string();
    let naming = naming.key();
    let rows = sqlx::query!(
        r#"SELECT ev.event_id AS "event_id!", ev.name, e.slug AS "slug!",
                  ev.location_type, ev.entirely_online AS "entirely_online: bool",
                  ev.also_online AS "also_online: bool",
                  ev.location_name, ev.location_description,
                  ev.address, ev.city, ev.state, ev.zip, ev.country,
                  ST_Y(ev.point) AS "latitude: f64",
                  ST_X(ev.point) AS "longitude: f64"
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
            zone: EventVenue {
                latitude: row.latitude,
                longitude: row.longitude,
                location_type: &row.location_type,
                entirely_online: row.entirely_online,
            }
            .zone(),
            place: Place::stored(StoredPlace {
                location_type: &row.location_type,
                entirely_online: row.entirely_online,
                also_online: row.also_online,
                name: &row.location_name,
                location_description: &row.location_description,
                street: &row.address,
                city: &row.city,
                state: &row.state,
                zip: &row.zip,
                country: &row.country,
                latitude: row.latitude,
                longitude: row.longitude,
                coverage: None,
            }),
            sessions: sessions.remove(&row.event_id).unwrap_or_default(),
            name: row.name,
            path: crate::event::detail::path(&row.slug),
        })
        .collect())
}

/// Those of `events` still to come or under way at `now`, soonest first,
/// those that never gave their dates last; and those that are over, latest
/// first.
pub fn by_time(events: &[ListedEvent], now: Timestamp) -> (Vec<&ListedEvent>, Vec<&ListedEvent>) {
    let (mut ahead, mut over): (Vec<&ListedEvent>, Vec<&ListedEvent>) =
        events.iter().partition(|event| event.ahead(now));
    ahead.sort_by_key(|event| {
        let begin = event.session(now).map(|session| session.begin);
        (begin.is_none(), begin)
    });
    over.sort_by_key(|event| std::cmp::Reverse(event.session(now).map(|session| session.begin)));
    (ahead, over)
}

/// `events` as a page lists them, still to come and over, under the heading
/// `title` (whose id is `id`); nothing at all when there are none.
#[derive(TemplateOnce)]
#[template(path = "pages/detail_event_list.stpl.html")]
pub struct EventList<'a> {
    pub id: &'a str,
    pub title: String,
    pub ahead: Vec<&'a ListedEvent>,
    pub over: Vec<&'a ListedEvent>,
    pub now: Timestamp,
}

impl<'a> EventList<'a> {
    pub fn new(id: &'a str, title: String, events: &'a [ListedEvent], now: Timestamp) -> Self {
        let (ahead, over) = by_time(events, now);
        EventList {
            id,
            title,
            ahead,
            over,
            now,
        }
    }
}

/// `events` as links in a page's Markdown, in the order its page lists
/// them: those to come, then those over.
pub fn markdown_links(events: &[ListedEvent], now: Timestamp) -> String {
    let (ahead, over) = by_time(events, now);
    ahead
        .iter()
        .chain(over.iter())
        .map(|event| site_link(&event.name, &event.path))
        .collect::<Vec<_>>()
        .join(", ")
}

#[cfg(test)]
pub mod tests {
    use assert2::check;

    use super::*;

    pub fn at(text: &str) -> Timestamp {
        text.parse().unwrap()
    }

    /// An event held online on `day` in November 2026, or never dated.
    pub fn listed(name: &str, day: Option<u32>) -> ListedEvent {
        ListedEvent {
            name: name.into(),
            path: format!("/events/{}", name.to_lowercase().replace(' ', "-")),
            zone: None,
            place: Place::Virtual,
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
    fn those_to_come_go_soonest_first_and_those_over_latest_first() {
        let events = vec![
            listed("Undated", None),
            listed("Later", Some(30)),
            listed("Long Ago", Some(2)),
            listed("Soon", Some(26)),
            listed("Lately", Some(20)),
        ];
        let (ahead, over) = by_time(&events, at("2026-11-24T12:00:00Z"));
        let names = |events: Vec<&ListedEvent>| {
            events
                .iter()
                .map(|event| event.name.clone())
                .collect::<Vec<_>>()
        };
        check!(names(ahead) == ["Soon", "Later", "Undated"]);
        check!(names(over) == ["Lately", "Long Ago"]);
    }

    #[test]
    fn the_list_puts_those_over_out_of_the_way_and_is_nothing_when_empty() {
        let events = vec![listed("Soon", Some(26)), listed("Lately", Some(20))];
        let now = at("2026-11-24T12:00:00Z");
        let html = EventList::new("events-title", "Events in Hike".into(), &events, now)
            .render_once()
            .unwrap();
        check!(
            html.contains(r#"<section class="detail__section" aria-labelledby="events-title">"#)
        );
        check!(html.contains(r#"<h2 id="events-title">Events in Hike</h2>"#));
        let soon = html
            .find(r#"<a class="detail__link-row detail__event" href="/events/soon">"#)
            .unwrap();
        let past = html.find("Show the past event").unwrap();
        let lately = html
            .find(r#"<a class="detail__link-row detail__event" href="/events/lately">"#)
            .unwrap();
        check!(soon < past);
        check!(past < lately);
        check!(html.contains(r#"<span class="detail__event-where">Virtual</span>"#));
        check!(html.contains(r#"<span class="detail__link-row-name">Soon</span>"#));
        check!(
            html.contains(
                r#"<span class="detail__event-when"><time datetime="2026-11-26T16:00:00Z""#
            )
        );

        let over = vec![listed("Lately", Some(20)), listed("Long Ago", Some(2))];
        let html = EventList::new("events-title", "Events".into(), &over, now)
            .render_once()
            .unwrap();
        check!(html.contains("None are coming up."));
        check!(html.contains("Show 2 past events"));
        check!(html.contains("Hide past events"));

        let none = EventList::new("events-title", "Events".into(), &[], now)
            .render_once()
            .unwrap();
        check!(none.trim().is_empty());
    }

    #[test]
    fn the_markdown_links_them_in_the_pages_order() {
        let events = vec![listed("Lately", Some(20)), listed("Soon", Some(26))];
        let site = crate::component::detail_page::markdown::site();
        check!(
            markdown_links(&events, at("2026-11-24T12:00:00Z"))
                == format!("[Soon](<{site}/events/soon>), [Lately](<{site}/events/lately>)")
        );
    }
}
