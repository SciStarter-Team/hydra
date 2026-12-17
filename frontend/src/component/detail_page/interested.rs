//! The members interested in a project, a few of them by name, on its page
//! under its likes and lists, as orrery's project page shows them: those
//! who joined it, saved it or like it, whose accounts may be shown
//! (`user.roster.interested`).
//!
//! Counting them reads every join of the project, which takes a while for
//! the few projects with tens of thousands. So the page waits only a moment
//! for them ([`WAIT`]); when they aren't known by then, it has a
//! placeholder that loads them once they are ([`members_fragment`]). They're cached
//! for an hour, and shown from the cache, while it's refreshed, after that.

use std::{sync::Arc, time::Duration};

use anyhow::Error;
use common::{
    message::{
        log::{ProjectLikersRequest, ProjectLikersResponse},
        participants::{Interested, InterestedMember, InterestedRequest},
        user::BasicInfo,
    },
    service::request,
};
use poem::{
    IntoResponse, handler,
    session::Session,
    web::{Html, Path},
};
use sailfish::TemplateOnce;
use ulid::Ulid;

use crate::{
    entity::{Entity, EntityKind},
    lazy_cache::{LazyCached, get_cached, get_cached_within},
    middleware::authorization::Authenticated,
};

/// How many are named.
const SAMPLE: u32 = 6;

/// How long the page waits for them before leaving them to be loaded after
/// it.
const WAIT: Duration = Duration::from_millis(50);

/// The size of a portrait, in CSS pixels.
const PORTRAIT: u32 = 32;

/// The members interested in the project `project_id`, cached on each
/// instance.
#[derive(Clone)]
struct InterestedIn {
    project_id: Ulid,
}

impl LazyCached for InterestedIn {
    fn cache_key(&self) -> String {
        format!("interested:{}", self.project_id)
    }

    fn max_age(&self) -> Duration {
        Duration::from_secs(60 * 60)
    }

    async fn fetch_fresh(&self) -> Result<String, Error> {
        let likers: ProjectLikersResponse = request(
            "log.project_likers",
            ProjectLikersRequest {
                project_id: self.project_id,
            },
        )
        .await?;
        let interested: Interested = request(
            "user.roster.interested",
            InterestedRequest {
                project_id: self.project_id,
                likers: likers.user_ids,
                sample: SAMPLE,
            },
        )
        .await?;
        Ok(serde_json::to_string(&interested)?)
    }
}

/// The strip on the project's page: its members, the placeholder that
/// loads them, or nothing.
#[derive(Clone, TemplateOnce)]
#[template(path = "pages/project_members.stpl.html")]
pub struct MembersStrip {
    pub target_id: String,
    pub shown: Shown,
}

#[derive(Clone)]
pub enum Shown {
    Members(Members),

    /// Not known yet: loaded after the page.
    Coming,

    /// Nobody to name.
    Nobody,
}

/// Those named, and how many more there are.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Members {
    pub named: Vec<Member>,
    pub more: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Member {
    /// Their profile.
    pub href: String,
    /// "Ada L.", or their handle.
    pub name: String,
    /// Their portrait, sized for the strip.
    pub portrait: Option<String>,
    /// What stands in for a portrait: their handle's first letter or digit.
    pub initial: String,
}

impl MembersStrip {
    /// The strip for the project `project_id`'s page, as soon as the page
    /// may wait for it. Members who can't be found out leave the page
    /// without the strip, rather than without the page.
    pub async fn for_page(project_id: Ulid) -> MembersStrip {
        let shown = match get_cached_within(&InterestedIn { project_id }, WAIT).await {
            Ok(Some(cached)) => shown(&cached).await,
            Ok(None) => Shown::Coming,
            Err(e) => {
                tracing::warn!(%project_id, "members interested in a project not found: {e:#}");
                Shown::Nobody
            }
        };
        MembersStrip {
            target_id: project_id.to_string(),
            shown,
        }
    }
}

/// What's cached, as the strip shows it.
async fn shown(cached: &str) -> Shown {
    match serde_json::from_str::<Interested>(cached) {
        Ok(interested) => match Members::of(interested).await {
            Some(members) => Shown::Members(members),
            None => Shown::Nobody,
        },
        Err(e) => {
            tracing::warn!("members interested in a project not read: {e}");
            Shown::Nobody
        }
    }
}

impl Members {
    /// `interested` as named, unless nobody is.
    async fn of(interested: Interested) -> Option<Members> {
        if interested.sample.is_empty() {
            return None;
        }
        let more = interested
            .total
            .saturating_sub(interested.sample.len() as u64);
        let mut named = Vec::with_capacity(interested.sample.len());
        for member in interested.sample {
            let portrait = if member.image.is_empty() {
                None
            } else {
                Some(
                    crate::thumbnail::thumbnail_url(&member.image, PORTRAIT * 2, PORTRAIT * 2)
                        .await,
                )
            };
            named.push(Member {
                href: format!("/profile?for={}", member.user_id),
                name: name(&member),
                initial: initial(&member.handle),
                portrait,
            });
        }
        Some(Members { named, more })
    }
}

/// "First L.": the first name, and the last name's initial if there is
/// one; with no first name, the handle.
fn name(member: &InterestedMember) -> String {
    if member.first_name.is_empty() {
        return member.handle.clone();
    }
    match member.last_name.chars().next() {
        Some(initial) => format!("{} {}.", member.first_name, initial.to_uppercase()),
        None => member.first_name.clone(),
    }
}

/// The first letter or digit of `handle`, as a capital.
fn initial(handle: &str) -> String {
    handle
        .chars()
        .find(|c| c.is_alphanumeric())
        .map(|c| c.to_uppercase().collect())
        .unwrap_or_default()
}

/// GET `/-detail/:id/members`: the strip, for the placeholder the page had
/// in its place, once the members are known; nothing, which takes the
/// placeholder away, when nobody is to be named.
#[handler]
pub async fn members_fragment(
    Path(id): Path<String>,
    Authenticated(user_info): Authenticated,
    session: &Session,
) -> poem::Result<poem::Response> {
    let id: Ulid = id
        .parse()
        .map_err(|_| poem::Error::from_status(poem::http::StatusCode::NOT_FOUND))?;
    let user: Option<Arc<BasicInfo>> = user_info;
    Entity::shown_target(EntityKind::Project, id, user.as_deref(), session).await?;
    let shown = match get_cached(&InterestedIn { project_id: id }).await {
        Ok(cached) => shown(&cached).await,
        Err(e) => {
            tracing::warn!(%id, "members interested in a project not found: {e:#}");
            Shown::Nobody
        }
    };
    let html = MembersStrip {
        target_id: id.to_string(),
        shown,
    }
    .render_once()
    .map_err(|e| {
        poem::Error::from_string(e.to_string(), poem::http::StatusCode::INTERNAL_SERVER_ERROR)
    })?;
    Ok(Html(html).into_response())
}

#[cfg(test)]
mod tests {
    use assert2::check;

    use super::*;

    fn member(first: &str, last: &str, handle: &str) -> InterestedMember {
        InterestedMember {
            user_id: Ulid::nil(),
            handle: handle.into(),
            first_name: first.into(),
            last_name: last.into(),
            image: String::new(),
        }
    }

    #[test]
    fn a_member_goes_by_first_name_and_initial_else_handle() {
        check!(name(&member("Ada", "lovelace", "ada")) == "Ada L.");
        check!(name(&member("Ada", "", "ada")) == "Ada");
        check!(name(&member("", "Lovelace", "countess")) == "countess");
        check!(initial("_bee_watcher") == "B");
        check!(initial("9lives") == "9");
        check!(initial("__") == "");
    }

    #[tokio::test]
    async fn the_strip_names_a_few_and_counts_the_rest() {
        let members = Members::of(Interested {
            total: 1456,
            sample: vec![member("Ada", "Lovelace", "ada"), member("", "", "bee")],
        })
        .await
        .unwrap();
        check!(members.more == 1454);

        let html = MembersStrip {
            target_id: Ulid::nil().to_string(),
            shown: Shown::Members(members),
        }
        .render_once()
        .unwrap();
        check!(html.contains("Members interested in this project</h2>"));
        check!(html.contains(&format!(r#"href="/profile?for={}""#, Ulid::nil())));
        check!(html.contains(r#"<span class="project__member-name">Ada L.</span>"#));
        check!(
            html.contains(r#"<span class="project__member-initial" aria-hidden="true">B</span>"#)
        );
        check!(html.contains("and 1,454 more"));

        let none_more = Members::of(Interested {
            total: 1,
            sample: vec![member("Ada", "Lovelace", "ada")],
        })
        .await
        .unwrap();
        let html = MembersStrip {
            target_id: Ulid::nil().to_string(),
            shown: Shown::Members(none_more),
        }
        .render_once()
        .unwrap();
        check!(!html.contains("more"));

        check!(
            Members::of(Interested {
                total: 3,
                sample: Vec::new()
            })
            .await
                == None
        );
    }

    #[test]
    fn members_not_known_yet_are_loaded_after_the_page_and_nobody_is_nothing() {
        let coming = MembersStrip {
            target_id: Ulid::nil().to_string(),
            shown: Shown::Coming,
        }
        .render_once()
        .unwrap();
        check!(coming.contains(&format!(
            r#"<div id="project-members" hx-get="/-detail/{}/members" hx-trigger="load" hx-swap="outerHTML"></div>"#,
            Ulid::nil()
        )));

        let nobody = MembersStrip {
            target_id: Ulid::nil().to_string(),
            shown: Shown::Nobody,
        }
        .render_once()
        .unwrap();
        check!(nobody.trim().is_empty());
    }
}
