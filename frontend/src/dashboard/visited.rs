//! The dashboard's Visited projects, as orrery's are: the projects someone
//! has clicked through to the sites of and hasn't yet said whether they
//! joined, each asking. "I joined" records a join; "I decided not to join"
//! records why, which the project's Stats page counts, and takes the
//! project off the list, or moves it to their saved projects.

use std::collections::HashMap;

use anyhow::{Error, anyhow};
use common::message::{
    dashboard::{EntitySummary, EntitySummaryKind},
    project_stats::{ClickedThrough, Reason, page_slug},
    user::{
        BasicInfo, BookmarkCreateRequest, BookmarkCreateResponse, JoinSource, ProjectDeclineRequest,
    },
};
use common::service::request;
use poem::{
    IntoResponse, Request, Response, handler,
    http::StatusCode,
    web::{Form, Html, Path, Redirect},
};
use sailfish::TemplateOnce;
use serde::Deserialize;
use std::sync::Arc;
use ulid::Ulid;

use crate::{
    dashboard::{EntityCardModel, entity_summary, fetch_bookmarked, fetch_joined, main},
    local_time::{TimeFormat, local_time},
    middleware::authorization::Authenticated,
    project::stats::slugs::projects_by_slug,
};

/// What "Another reason" is sent as, the reason then being in their own
/// words.
const OTHER: &str = "other";

/// A project someone has clicked through to and not said whether they
/// joined.
pub struct Visited {
    pub project: EntityCardModel,
    /// When they first clicked through, RFC 3339.
    pub first: String,
}

impl Visited {
    fn id(&self) -> &str {
        &self.project.id
    }
}

/// The projects `user_id` has clicked through to and not said whether they
/// joined, latest first. `joined` is the projects they have joined.
pub async fn load(user_id: Ulid, joined: &[EntitySummary]) -> Result<Vec<Visited>, Error> {
    let (clicked, declined, slugs) = tokio::try_join!(
        request::<ClickedThrough>("log.user_clickthroughs", user_id),
        request::<Vec<Ulid>>("user.declines.by_user", user_id),
        projects_by_slug(),
    )?;

    let mut first: HashMap<Ulid, String> = HashMap::new();
    let mut clicked_at = |project: Ulid, when: String| {
        first
            .entry(project)
            .and_modify(|earliest| {
                if when < *earliest {
                    *earliest = when.clone();
                }
            })
            .or_insert(when);
    };
    for click in clicked.from_pages {
        if let Some(project) = page_slug(&click.at).and_then(|slug| slugs.get(&slug)) {
            clicked_at(*project, click.when);
        }
    }
    for click in clicked.from_exchanges {
        if let Ok(project) = click.at.parse() {
            clicked_at(project, click.when);
        }
    }

    for answered in joined.iter().map(|summary| summary.id).chain(declined) {
        first.remove(&answered);
    }

    let ids: Vec<String> = first.keys().map(Ulid::to_string).collect();
    let mut visited: Vec<Visited> = entity_summary::lookup_batch(&ids)
        .await?
        .iter()
        .filter(|summary| summary.kind == EntitySummaryKind::Project)
        .filter_map(|summary| {
            Some(Visited {
                first: first.get(&summary.id)?.clone(),
                project: EntityCardModel::from_summary(summary),
            })
        })
        .collect();
    visited.sort_by(|a, b| b.first.cmp(&a.first));
    Ok(visited)
}

/// The list, as the dashboard shows it.
#[derive(TemplateOnce)]
#[template(path = "dashboard/_partials/visited_section.stpl.html")]
pub struct VisitedSection {
    pub visited: Vec<Visited>,
}

/// How many projects are waiting for an answer, beside the list's heading;
/// with `oob`, sent out of band once one is answered.
#[derive(TemplateOnce)]
#[template(path = "dashboard/_partials/visited_count.stpl.html")]
pub struct VisitedCount {
    pub count: usize,
    pub oob: bool,
}

/// How many projects someone has joined; with `oob`, sent out of band once
/// they say they joined another.
#[derive(TemplateOnce)]
#[template(path = "dashboard/_partials/joined_count.stpl.html")]
pub struct JoinedCount {
    pub count: usize,
    pub oob: bool,
}

/// What someone said about a project they visited, in place of its
/// question.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Answer {
    Joined,
    Removed,
    Saved,
}

#[derive(TemplateOnce)]
#[template(path = "dashboard/_partials/visited_answered.stpl.html")]
struct Answered {
    id: Ulid,
    name: String,
    answer: Answer,
}

/// What to do with a project someone didn't join.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Next {
    #[default]
    Remove,
    Save,
}

#[derive(Debug, Deserialize)]
pub struct Declined {
    reason: String,
    #[serde(default)]
    words: String,
    #[serde(default)]
    next: Next,
}

impl Declined {
    /// The reason as it's kept: one offered, by its code, or their own
    /// words, which may be none. `None` for a reason that isn't offered.
    fn reason(&self) -> Option<String> {
        if self.reason == OTHER {
            Some(self.words.trim().to_owned())
        } else {
            Reason::of(&self.reason).map(|reason| reason.code().to_owned())
        }
    }
}

fn signed_in(user_info: Option<Arc<BasicInfo>>) -> Result<Arc<BasicInfo>, Error> {
    user_info.ok_or_else(|| anyhow!("Login required"))
}

/// `POST /dashboard/visited/:project_id/joined`: they joined it.
#[handler]
pub async fn said_joined(
    req: &Request,
    Path(project_id): Path<Ulid>,
    Authenticated(user_info): Authenticated,
) -> Result<Response, Error> {
    let user = signed_in(user_info)?;
    crate::project::join(user.user_id, &project_id.to_string(), JoinSource::Explicit).await?;
    answered(req, &user, project_id, Answer::Joined).await
}

/// `POST /dashboard/visited/:project_id/declined`: they decided not to join
/// it, and why.
#[handler]
pub async fn said_declined(
    req: &Request,
    Path(project_id): Path<Ulid>,
    Authenticated(user_info): Authenticated,
    Form(declined): Form<Declined>,
) -> Result<Response, Error> {
    let user = signed_in(user_info)?;
    let Some(reason) = declined.reason() else {
        return Ok(StatusCode::BAD_REQUEST.into_response());
    };

    request::<()>(
        "user.declines.create",
        ProjectDeclineRequest {
            user_id: user.user_id,
            project_id,
            reason,
        },
    )
    .await?;

    let answer = match declined.next {
        Next::Remove => Answer::Removed,
        Next::Save => {
            let _: BookmarkCreateResponse = request(
                "user.bookmarks.create",
                BookmarkCreateRequest {
                    user_id: user.user_id,
                    project_id: project_id.to_string(),
                },
            )
            .await?;
            Answer::Saved
        }
    };
    answered(req, &user, project_id, answer).await
}

/// The answer to an answer: under htmx, the project's thanks in place of
/// its question, with whatever else on the dashboard it changed out of
/// band; otherwise, the dashboard again.
async fn answered(
    req: &Request,
    user: &BasicInfo,
    project_id: Ulid,
    answer: Answer,
) -> Result<Response, Error> {
    if !crate::htmx::from_htmx(req) {
        return Ok(Redirect::see_other("/dashboard").into_response());
    }

    let user_id = user.user_id.to_string();
    let joined = fetch_joined(&user_id).await?;
    let remaining = load(user.user_id, &joined).await?.len();
    let name = entity_summary::lookup_batch(&[project_id.to_string()])
        .await?
        .into_iter()
        .next()
        .map(|summary| summary.name)
        .unwrap_or_default();

    let mut html = Answered {
        id: project_id,
        name,
        answer,
    }
    .render_once()?;
    html.push_str(
        &VisitedCount {
            count: remaining,
            oob: true,
        }
        .render_once()?,
    );
    match answer {
        Answer::Joined => {
            html.push_str(
                &main::joined_section(&joined, 0)
                    .out_of_band()
                    .render_once()?,
            );
            html.push_str(
                &JoinedCount {
                    count: joined.len(),
                    oob: true,
                }
                .render_once()?,
            );
        }
        Answer::Saved => {
            let (saved, _) = fetch_bookmarked(&user_id).await?;
            html.push_str(&main::saves_section(&saved, 0).out_of_band().render_once()?);
        }
        Answer::Removed => {}
    }
    Ok(Html(html).into_response())
}

#[cfg(test)]
mod tests {
    use super::*;
    use assert2::check;

    fn declined(reason: &str, words: &str) -> Declined {
        Declined {
            reason: reason.to_owned(),
            words: words.to_owned(),
            next: Next::Remove,
        }
    }

    #[test]
    fn a_reason_is_one_offered_or_their_own_words() {
        check!(declined("timing", "ignored").reason() == Some("timing".to_owned()));
        check!(declined(OTHER, "  Too far away ").reason() == Some("Too far away".to_owned()));
        check!(declined(OTHER, "").reason() == Some(String::new()));
        check!(declined("made-up", "").reason() == None);
    }
}
