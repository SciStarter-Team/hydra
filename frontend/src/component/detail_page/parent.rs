//! What a project or an event is part of, as its page names it, in a small
//! line over its name ("Part of …", `.detail__part-of`), and links it: the
//! larger project a project is part of, or the larger event an event is.
//! Named only while that one is published, as orrery's `Parent::of` does.

use anyhow::Error;
use common::shared::db;
use ulid::Ulid;

use crate::entity::EntityKind;

/// A published project or event another is part of.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Parent {
    pub name: String,

    /// The path of its page.
    pub path: String,

    /// Whether it's an event, and not a project.
    pub is_event: bool,
}

impl Parent {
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
        Ok(Some(Parent {
            name: row.name,
            path: row.kind.path(&row.slug),
            is_event: row.kind == EntityKind::Event,
        }))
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
