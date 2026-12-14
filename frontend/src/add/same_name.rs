//! The note under a form's name field when SciStarter already lists an
//! event or a project by the name typed, as orrery's
//! src/detail/form/same_name.rs tells it: how many, and a link to the
//! newest, so that someone adding theirs again can edit it instead. A note,
//! not a problem: it takes no part in the form's checks.
//!
//! Names are compared as possible duplicates compare them
//! ([`name_key`]). Only published ones count, and of projects, not those
//! marked duplicates or tests; the one being edited doesn't match itself.
//! The form shows the note for the name it was rendered with
//! ([`SameNameHolder`]), and asks again ([`same_name`]) as the name is
//! typed.

use anyhow::Error;
use common::shared::db;
use poem::{
    handler,
    web::{Html, Query},
};
use sailfish::TemplateOnce;
use serde::Deserialize;
use ulid::Ulid;

use crate::{
    middleware::same_origin::SameOrigin, project::possible_duplicate::name_key, rewrite::Described,
};

/// Where the form asks.
pub const PATH: &str = "/add/same-name";

/// One listed under a kind: its id, its name, and the path of its page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Listed {
    pub id: String,
    pub name: String,
    pub path: String,
}

/// What's already listed under a name: how many, and the newest of them.
#[derive(Debug, Clone, PartialEq, Eq, TemplateOnce)]
#[template(path = "site/same_name.stpl.html")]
pub struct SameName {
    pub kind: Described,
    pub newest: Option<Listed>,
    pub count: usize,
}

impl SameName {
    /// Nothing listed under the name, as there is under no name at all.
    pub fn none(kind: Described) -> SameName {
        SameName {
            kind,
            newest: None,
            count: 0,
        }
    }

    /// Those among `listed`, newest first, named `name`, but for the one
    /// with the id `except`.
    pub fn among(
        kind: Described,
        name: &str,
        except: Option<Ulid>,
        listed: impl IntoIterator<Item = Listed>,
    ) -> SameName {
        let key = name_key(name);
        if key.is_empty() {
            return SameName::none(kind);
        }
        let except = except.map(|id| id.to_string());
        let mut same = listed
            .into_iter()
            .filter(|listed| Some(&listed.id) != except.as_ref() && name_key(&listed.name) == key);
        let newest = same.next();
        let count = newest.as_ref().map_or(0, |_| 1 + same.count());
        SameName {
            kind,
            newest,
            count,
        }
    }

    /// Those published of `kind` named `name`, but for `except`.
    pub async fn of(kind: Described, name: &str, except: Option<Ulid>) -> Result<SameName, Error> {
        if name_key(name).is_empty() {
            return Ok(SameName::none(kind));
        }
        let listed = match kind {
            Described::Project => sqlx::query!(
                r#"SELECT p.project_id AS id, p.name, ent.slug
                   FROM projects p
                   JOIN entities ent ON ent.target = p.project_id AND ent.kind = 'Project'
                   WHERE ent.publish = 1 AND NOT p.duplicate AND NOT p.is_test
                   ORDER BY unixepoch(p.created, 'subsec') DESC, p.project_id DESC"#
            )
            .fetch_all(db())
            .await?
            .into_iter()
            .map(|row| Listed {
                id: row.id,
                name: row.name,
                path: crate::project::detail::path(&row.slug),
            })
            .collect::<Vec<_>>(),
            Described::Event => sqlx::query!(
                r#"SELECT e.event_id AS id, e.name, ent.slug
                   FROM events e
                   JOIN entities ent ON ent.target = e.event_id AND ent.kind = 'Event'
                   WHERE ent.publish = 1
                   ORDER BY unixepoch(e.created, 'subsec') DESC, e.event_id DESC"#
            )
            .fetch_all(db())
            .await?
            .into_iter()
            .map(|row| Listed {
                id: row.id,
                name: row.name,
                path: crate::event::detail::path(&row.slug),
            })
            .collect(),
        };
        Ok(SameName::among(kind, name, except, listed))
    }

    /// How the note names one of the kind, several, and with what article.
    fn words(&self) -> (&'static str, &'static str, &'static str) {
        match self.kind {
            Described::Event => ("An", "event", "events"),
            Described::Project => ("A", "project", "projects"),
        }
    }
}

/// Where a form shows the note, under its name field: the note for the
/// name the form was rendered with, and, as the name is typed, the note for
/// that (`input` on `#{kind}-name`, half a second after the typing stops).
/// Morphed in place, so that the live region speaks only when the note
/// changes.
#[derive(TemplateOnce)]
#[template(path = "site/same_name_holder.stpl.html")]
pub struct SameNameHolder {
    same: SameName,
    /// The one being edited, which its own name doesn't match.
    except: Option<Ulid>,
}

impl SameNameHolder {
    pub async fn of(kind: Described, name: &str, except: Option<Ulid>) -> Result<Self, Error> {
        Ok(SameNameHolder {
            same: SameName::of(kind, name, except).await?,
            except,
        })
    }

    /// One showing no note, as for a form not yet given a name.
    pub fn none(kind: Described) -> Self {
        SameNameHolder {
            same: SameName::none(kind),
            except: None,
        }
    }

    /// The id of the holder, which the name field is described by.
    pub fn id(kind: Described) -> String {
        format!("{}-name-same", kind.noun())
    }
}

#[derive(Debug, Deserialize)]
pub struct SameNameQuery {
    kind: Described,
    #[serde(default)]
    name: String,
    #[serde(default)]
    except: String,
}

/// GET `/add/same-name?kind=event|project&name=&except=` — the note for
/// the name, or nothing. Only for the site's own pages; it lists only
/// what's published, so it asks no one to sign in.
#[handler]
#[tracing::instrument]
pub async fn same_name(
    _: SameOrigin,
    Query(query): Query<SameNameQuery>,
) -> poem::Result<Html<String>> {
    let except = query.except.parse().ok();
    let same = SameName::of(query.kind, &query.name, except).await?;
    Ok(Html(same.render_once().map_err(Error::from)?))
}

#[cfg(test)]
mod tests;
