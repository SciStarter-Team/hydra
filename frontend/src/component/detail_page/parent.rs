//! What a project or an event is part of, which its page relates to it
//! ([`super::linked::Related`]): the larger project a project is part of, or
//! the larger event an event, or a project, is. Named only while that one is
//! published, as orrery's `Parent::of` does.

use anyhow::Error;
use common::{shared::db, timestring::TimeString};
use jiff::Timestamp;
use ulid::Ulid;

use crate::{
    entity::EntityKind,
    event::{EventInstance, session::Session},
};

/// A published project or event another is part of.
#[derive(Debug, Clone, PartialEq)]
pub struct Parent {
    pub name: String,

    /// The path of its page.
    pub path: String,

    /// Whether it's an event, and not a project.
    pub is_event: bool,

    /// An event's sessions, earliest first, which say whether it's over;
    /// none for a project, or an event that never gave its dates.
    pub sessions: Vec<Session>,
}

impl Parent {
    /// Whether it's still to come or under way at `now`: a project always
    /// is, and so is an event that never gave its dates.
    pub fn is_on(&self, now: Timestamp) -> bool {
        super::events::is_on(&self.sessions, now)
    }

    /// The project or event `target`, while its page is published.
    pub async fn published(target: Ulid) -> Result<Option<Self>, Error> {
        let id = target.to_string();
        let Some(row) = sqlx::query!(
            r#"SELECT ent.kind AS "kind!: EntityKind", ent.slug AS "slug!",
                      COALESCE(ev.name, p.name) AS "name!: String"
               FROM entities ent
               LEFT JOIN events ev ON ent.kind = 'Event' AND ev.event_id = ent.target
               LEFT JOIN projects p ON ent.kind = 'Project' AND p.project_id = ent.target
               WHERE ent.target = ? AND ent.kind IN ('Event', 'Project') AND ent.publish = 1
                 AND COALESCE(ev.name, p.name) IS NOT NULL
               LIMIT 1"#,
            id
        )
        .fetch_optional(db())
        .await?
        else {
            return Ok(None);
        };
        let is_event = row.kind == EntityKind::Event;
        let sessions = match is_event {
            true => sessions_of(&id).await?,
            false => Vec::new(),
        };
        Ok(Some(Parent {
            name: row.name,
            path: row.kind.path(&row.slug),
            is_event,
            sessions,
        }))
    }

    /// It as schema.org data on another page links to it: by reference, its
    /// own page describing it, as orrery's `Parent::reference` gives it.
    /// Given a type, it would be a thing search engines judge on its own, and
    /// an `Event` without the dates and place only its own page gives is one
    /// they reject.
    pub fn reference(&self) -> serde_json::Value {
        let url = format!("{}{}", super::markdown::site(), self.path);
        serde_json::json!({"@id": url, "name": self.name, "url": url})
    }

    /// What the stored id `target` names, while it's published: none for
    /// none, or for what isn't an id.
    pub async fn of_stored(target: Option<&str>) -> Result<Option<Self>, Error> {
        match target.map(str::trim).and_then(|target| target.parse().ok()) {
            Some(target) => Self::published(target).await,
            None => Ok(None),
        }
    }
}

/// The sessions of the event `event_id`, earliest first.
async fn sessions_of(event_id: &str) -> Result<Vec<Session>, Error> {
    let mut sessions = Vec::new();
    for row in sqlx::query!(
        r#"SELECT "begin", "end" FROM event_instances WHERE event_id = ? ORDER BY "begin""#,
        event_id
    )
    .fetch_all(db())
    .await?
    {
        let instance = EventInstance {
            begin: TimeString::try_from(row.begin)?,
            end: TimeString::try_from(row.end)?,
        };
        sessions.extend(Session::of(&instance));
    }
    Ok(sessions)
}
