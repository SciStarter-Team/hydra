//! The forms' links to other projects and events, which the project form
//! and the event form share: those picked, each by its id and the name the
//! form shows ([`Related`]), the picker that adds them ([`RelatedPicker`]),
//! a combobox whose options the search sends ([`related_search`]), and the
//! names and kinds of those saved.
//!
//! A project's form links it to the larger project it's part of and to its
//! connected projects; an event's, to the larger event it's part of and to
//! the projects people take part in it through.

use std::collections::{BTreeMap, HashMap};

use anyhow::Error;
use common::{message::user::BasicInfo, shared::db, timestring::TimeString};
use poem::{
    IntoResponse, Response, handler,
    http::StatusCode,
    web::{Html, Query},
};
use sailfish::TemplateOnce;
use serde::Deserialize;
use ulid::Ulid;

use super::name_match::NameMatch;
use crate::{
    component::floating_field::FormErrors,
    local_time::{Clocks, TimeFormat, zoned_time},
    middleware::authorization::Authenticated,
    project::push_listed_project,
};

/// Where the pickers search.
pub const SEARCH_PATH: &str = "/add/related";

/// The most a search offers.
const SEARCH_LIMIT: i64 = 10;

/// A project or an event a form links to: its id, and its name to show.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Related {
    /// Hydra's id for it.
    pub id: String,
    pub name: String,
}

impl Related {
    /// Its id, when it's one.
    pub fn ulid(&self) -> Option<Ulid> {
        self.id.trim().parse().ok()
    }

    /// The one saved as `id`, by its name in `names`, or by its id when it
    /// has none there.
    pub fn saved(id: &Ulid, names: &HashMap<Ulid, String>) -> Related {
        Related {
            id: id.to_string(),
            name: names.get(id).cloned().unwrap_or_else(|| id.to_string()),
        }
    }
}

/// One link as the form submits it: the hidden `[id]` and `[name]` of a
/// picked one.
#[derive(Debug, Default, Clone, Deserialize)]
#[serde(default)]
pub struct RelatedSubmission {
    id: String,
    name: String,
}

impl RelatedSubmission {
    /// The link, when it names one.
    pub fn read(self) -> Option<Related> {
        let id = self.id.trim();
        (!id.is_empty()).then(|| Related {
            id: id.to_string(),
            name: self.name,
        })
    }

    /// The links of a list as submitted, `<list>[<key>][id]`, in the order
    /// of their keys, which is the order they were picked in.
    pub fn read_list(list: &BTreeMap<u32, RelatedSubmission>) -> Vec<Related> {
        list.values().cloned().filter_map(Self::read).collect()
    }
}

/// What a picker finds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Finds {
    Projects,
    Events,
}

impl Finds {
    /// As the search is asked for it (`kind`).
    pub fn key(self) -> &'static str {
        match self {
            Finds::Projects => "project",
            Finds::Events => "event",
        }
    }

    /// What a picker's search box says before anything is typed in it.
    pub fn placeholder(self) -> &'static str {
        match self {
            Finds::Projects => "Search SciStarter projects",
            Finds::Events => "Search SciStarter events",
        }
    }

    /// The words of the button that takes a picked one back out.
    pub fn remove(self) -> &'static str {
        match self {
            Finds::Projects => "Remove project",
            Finds::Events => "Remove event",
        }
    }

    /// The words of the button that brings back the search, once a field
    /// that holds several has one.
    pub fn add_another(self) -> &'static str {
        match self {
            Finds::Projects => "+ Add another project",
            Finds::Events => "+ Add another event",
        }
    }

    /// What a picker says, where its options would be, when a search finds
    /// nothing.
    pub fn nothing_found(self) -> &'static str {
        match self {
            Finds::Projects => "No matching projects found. Try another search.",
            Finds::Events => "No matching events found. Try another search.",
        }
    }

    fn of_key(key: &str) -> Option<Self> {
        [Finds::Projects, Finds::Events]
            .into_iter()
            .find(|finds| finds.key() == key)
    }

    /// Those of `ids` that are saved projects, or events, as this finds,
    /// each once, in the order given.
    pub async fn existing(self, ids: &[Ulid]) -> Result<Vec<Ulid>, Error> {
        let sent = serde_json::to_string(&ids.iter().map(Ulid::to_string).collect::<Vec<_>>())?;
        let found: Vec<String> = match self {
            Finds::Projects => {
                sqlx::query_scalar!(
                    r#"SELECT project_id AS "id!" FROM projects
                       WHERE project_id IN (SELECT value FROM json_each(?))"#,
                    sent
                )
                .fetch_all(db())
                .await?
            }
            Finds::Events => {
                sqlx::query_scalar!(
                    r#"SELECT event_id AS "id!" FROM events
                       WHERE event_id IN (SELECT value FROM json_each(?))"#,
                    sent
                )
                .fetch_all(db())
                .await?
            }
        };
        let mut existing = Vec::new();
        for id in ids {
            if found.contains(&id.to_string()) && !existing.contains(id) {
                existing.push(*id);
            }
        }
        Ok(existing)
    }
}

/// The names of the projects and events `ids`, by id; one not saved is left
/// out.
pub async fn names(ids: &[Ulid]) -> Result<HashMap<Ulid, String>, Error> {
    let sent = serde_json::to_string(&ids.iter().map(Ulid::to_string).collect::<Vec<_>>())?;
    let rows = sqlx::query!(
        r#"SELECT project_id AS "id!", name AS "name!" FROM projects
           WHERE project_id IN (SELECT value FROM json_each(?1))
           UNION ALL
           SELECT event_id AS "id!", name AS "name!" FROM events
           WHERE event_id IN (SELECT value FROM json_each(?1))"#,
        sent
    )
    .fetch_all(db())
    .await?;
    Ok(rows
        .into_iter()
        .filter_map(|row| Some((row.id.parse().ok()?, row.name)))
        .collect())
}

/// The pickers, by the field their picks are submitted as.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RelatedList {
    /// The larger project or event it's part of: one at most.
    PartOf,
    /// A project's connected projects.
    AssociatedProjects,
    /// The projects people take part in an event through.
    Projects,
}

impl RelatedList {
    const ALL: [RelatedList; 3] = [
        RelatedList::PartOf,
        RelatedList::AssociatedProjects,
        RelatedList::Projects,
    ];

    /// The picker named `name`.
    fn named(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|list| list.name() == name)
    }

    pub fn name(self) -> &'static str {
        match self {
            RelatedList::PartOf => "part_of",
            RelatedList::AssociatedProjects => "associated_projects",
            RelatedList::Projects => "projects",
        }
    }

    /// Whether it holds one at most, which a new pick replaces.
    pub fn single(self) -> bool {
        self == RelatedList::PartOf
    }

    /// The id of the list of what its search found, whose options are
    /// numbered after it.
    pub fn results_id(self) -> String {
        format!("{}-results", self.name())
    }

    /// The id of what says aloud how many its search found.
    pub fn status_id(self) -> String {
        format!("{}-status", self.name())
    }

    /// The id of where the picker says its search found nothing.
    pub fn nothing_id(self) -> String {
        format!("{}-nothing", self.name())
    }

    /// The id of its help.
    pub fn help_id(self) -> String {
        format!("{}-help", self.name())
    }

    /// The name under which the link picked at `place` (from 0) is
    /// submitted.
    pub fn prefix(self, place: usize) -> String {
        if self.single() {
            self.name().to_string()
        } else {
            format!("{}[{}]", self.name(), place + 1)
        }
    }
}

/// What a search is asked: what was typed, which picker asks and what it
/// finds, and what it's to leave out, so that they don't take up the
/// matches: the one being edited (`not`), which isn't offered as linked to
/// itself, and those already picked (each picked one's `[id]`, as the picker
/// submits it). What isn't an id is ignored.
#[derive(Debug)]
pub struct RelatedQuery {
    pub q: String,
    pub picker: Option<RelatedList>,
    pub finds: Option<Finds>,
    /// The one being edited.
    pub not: Option<Ulid>,
    pub leave_out: Vec<Ulid>,
}

impl RelatedQuery {
    pub fn of(pairs: Vec<(String, String)>) -> Self {
        let mut query = RelatedQuery {
            q: String::new(),
            picker: None,
            finds: None,
            not: None,
            leave_out: Vec::new(),
        };
        for (key, value) in pairs {
            match key.as_str() {
                "q" => query.q = value,
                "picker" => query.picker = RelatedList::named(&value),
                "kind" => query.finds = Finds::of_key(&value),
                "not" => query.not = value.trim().parse().ok(),
                key if key.ends_with("[id]") => {
                    query.leave_out.extend(value.trim().parse::<Ulid>().ok());
                }
                _ => {}
            }
        }
        query.leave_out.extend(query.not);
        query
    }
}

/// One project or event a search found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Found {
    pub id: String,
    pub name: String,

    /// For an event, its first date, as HTML ([`zoned_time`]), when it has
    /// one.
    pub when: Option<String>,

    /// For an event, whether it's still waiting to be published.
    pub unpublished: bool,
}

/// What was found, as the picker's options, each by its name and, for an
/// event, when it is and whether it's still waiting to be published, which
/// tells same-named ones apart; and, out of band, how many, said aloud, and
/// whether it was nothing ([`RelatedNothing`]). `found` is `None` when
/// nothing was searched for, which clears both.
#[derive(TemplateOnce)]
#[template(path = "site/related_results.stpl.html")]
pub struct RelatedResults {
    pub picker: RelatedList,
    pub finds: Finds,
    pub found: Option<Vec<Found>>,
}

/// Where a picker's options would be, a line saying its search found
/// nothing, as orrery's picker says it: hidden unless `shown`; out of band
/// (`oob`) in the search's reply.
#[derive(TemplateOnce)]
#[template(path = "site/related_nothing.stpl.html")]
pub struct RelatedNothing {
    pub picker: RelatedList,
    pub finds: Finds,
    pub shown: bool,
    pub oob: bool,
}

/// The projects whose names contain `q`, apart from `leave_out`, in
/// [`NameMatch`] order and then by name: those the project finder lists
/// unless asked for any status,
/// still going ([`push_listed_project`]), and not kept out of searches
/// ([`crate::tag::NOT_IN_SEARCH`]), as orrery's picker offers them. One
/// picked already stays picked, whatever it has become.
async fn search_projects(q: &str, leave_out: &[Ulid]) -> Result<Vec<Found>, Error> {
    let leave_out =
        serde_json::to_string(&leave_out.iter().map(Ulid::to_string).collect::<Vec<_>>())?;
    let matched = NameMatch::of(q);
    let mut query = sqlx::QueryBuilder::<sqlx::Sqlite>::new(
        "SELECT p.project_id, p.name \
         FROM projects p \
         JOIN entities ent ON ent.target = p.project_id AND ent.kind = 'Project' \
         WHERE ent.publish = 1 AND ",
    );
    matched.push_matches(&mut query, "p.name");
    push_listed_project(&mut query, true);
    crate::tag::push_not_kept_from_search(&mut query, "project_tags", "project_id", "p.project_id");
    query.push(" AND p.project_id NOT IN (SELECT value FROM json_each(");
    query.push_bind(leave_out);
    query.push(")) ORDER BY ");
    matched.push_order(&mut query, "p.name");
    query.push(", p.name, p.project_id LIMIT ");
    query.push_bind(SEARCH_LIMIT);

    let rows = query
        .build_query_as::<(String, String)>()
        .fetch_all(db())
        .await?;
    Ok(rows
        .into_iter()
        .map(|(id, name)| Found {
            id,
            name,
            when: None,
            unpublished: false,
        })
        .collect())
}

/// The published events whose names contain `q`, and those waiting to be
/// published that `user` made or manages, apart from `leave_out` and those
/// over at `now` (whose last date has ended; one never dated isn't), as
/// orrery's picker offers larger events: in [`NameMatch`] order, then by
/// name, those of a name latest first.
async fn search_events(
    q: &str,
    user: &BasicInfo,
    leave_out: &[Ulid],
    now: TimeString,
) -> Result<Vec<Found>, Error> {
    let user_id = user.user_id.to_string();
    let leave_out =
        serde_json::to_string(&leave_out.iter().map(Ulid::to_string).collect::<Vec<_>>())?;
    let matched = NameMatch::of(q);
    let mut query = sqlx::QueryBuilder::<sqlx::Sqlite>::new(
        "SELECT e.event_id, e.name, COALESCE(ent.publish, 0), \
                (SELECT MIN(i.begin) FROM event_instances i WHERE i.event_id = e.event_id) AS first \
         FROM events e \
         LEFT JOIN entities ent ON ent.target = e.event_id AND ent.kind = 'Event' \
         WHERE ",
    );
    matched.push_matches(&mut query, "e.name");
    query.push(" AND (ent.publish = 1 OR e.page_creator_id = ");
    query.push_bind(user_id.clone());
    query.push(" OR EXISTS (SELECT 1 FROM event_page_editors m WHERE m.event_id = e.event_id AND m.user_id = ");
    query.push_bind(user_id);
    query.push(")) AND e.event_id NOT IN (SELECT value FROM json_each(");
    query.push_bind(leave_out);
    // Not one that's over: its last date has ended. One never dated isn't.
    query.push(")) AND COALESCE((SELECT MAX(i.\"end\") FROM event_instances i WHERE i.event_id = e.event_id) >= ");
    query.push_bind(now.to_string());
    query.push(", 1) ORDER BY ");
    matched.push_order(&mut query, "e.name");
    query.push(", e.name, first DESC NULLS LAST, e.event_id LIMIT ");
    query.push_bind(SEARCH_LIMIT);

    type Row = (String, String, bool, Option<String>);
    let rows = query.build_query_as::<Row>().fetch_all(db()).await?;
    let zones = crate::event::zone::of_events(rows.iter().map(|row| row.0.as_str())).await?;
    Ok(rows
        .into_iter()
        .map(|(id, name, published, first)| Found {
            when: first
                .map(|first| zoned_time(&first, TimeFormat::ShortDate, Clocks::of(zones.get(&id)))),
            unpublished: !published,
            id,
            name,
        })
        .collect())
}

/// GET `/add/related?kind=&picker=&q=` -- the projects or events whose names
/// contain what's typed, to link to: a picker's options. Only for those
/// signed in, who are the only ones the forms are shown to. An event's
/// picker for the larger event (`not`, the event being edited) leaves out
/// the events under it too, which it can't be part of.
#[handler]
#[tracing::instrument]
pub async fn related_search(
    Authenticated(user_info): Authenticated,
    Query(pairs): Query<Vec<(String, String)>>,
) -> poem::Result<Response> {
    let Some(user) = user_info else {
        return Err(poem::Error::from_status(StatusCode::NOT_FOUND));
    };
    let mut query = RelatedQuery::of(pairs);
    let (Some(picker), Some(finds)) = (query.picker, query.finds) else {
        return Err(poem::Error::from_status(StatusCode::BAD_REQUEST));
    };
    let q = query.q.trim();
    let found = if q.is_empty() {
        None
    } else {
        Some(match finds {
            Finds::Projects => search_projects(q, &query.leave_out).await?,
            Finds::Events => {
                if let Some(event_id) = query.not {
                    query
                        .leave_out
                        .extend(crate::event::part_of::below(event_id).await?);
                }
                search_events(q, &user, &query.leave_out, TimeString::now()).await?
            }
        })
    };
    Ok(Html(
        RelatedResults {
            picker,
            finds,
            found,
        }
        .render_once()
        .map_err(Error::from)?,
    )
    .into_response())
}

/// A field's links: those picked, each removable, over the search that adds
/// them.
#[derive(TemplateOnce)]
#[template(path = "site/related_picker.stpl.html")]
pub struct RelatedPicker<'a> {
    /// The field they're submitted as.
    pub list: RelatedList,
    pub finds: Finds,
    pub label: &'static str,
    pub help: &'static str,
    pub picked: Vec<&'a Related>,

    /// The id of the one being edited, which isn't offered; blank for a new
    /// one.
    pub not: &'a str,

    /// What stopped the last submission, of which those about the field are
    /// told under it.
    pub errors: &'a FormErrors,
}

/// One link picked, submitted under `prefix`: blank in the template the
/// picker's script copies.
#[derive(TemplateOnce)]
#[template(path = "site/related_item.stpl.html")]
pub struct RelatedItem<'a> {
    pub prefix: String,
    pub id: &'a str,
    pub name: &'a str,
    pub finds: Finds,
}

#[cfg(test)]
mod tests;
