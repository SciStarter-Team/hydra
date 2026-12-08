//! A project's page, in the look Darlene approved for orrery's (src/project/
//! page.rs there): its picture over its goal, task and where, then its
//! description, how to get started, its details and its reviews; and beside
//! them a panel of the ways to take part, and projects the visitor may like.
//! The page isn't edited in place: its editors are shown the way to the
//! project's edit form.
//!
//! What a visitor does on the page (liking it, listing it, saying they've
//! joined, reviewing it, connecting their account on its platform) swaps in
//! the part of the page that changed.

use std::sync::Arc;

use anyhow::Error;
use common::message::{
    log::{ReviewEntry, ReviewSetRequest},
    user::{BasicInfo, JoinSource},
};
use common::service::request;
use jiff::Timestamp;
use poem::{
    IntoResponse, handler,
    http::StatusCode,
    web::{Form, Html, Path},
};
use sailfish::TemplateOnce;
use ulid::Ulid;

use super::{
    DESCRIPTION_LIMIT, DetailPageKind, PageHead, PlatformAccountForm, PlatformAccountOutcome,
    PlatformAccountVisitor, Representation, ReviewForDisplay, cached_project_reviews,
    edit_permission, enrich_reviews, fresh_project_reviews, json_ld, markdown_response,
    page_response, summary_of,
};
use crate::{
    component::Head,
    entity::{Entity, EntityKind},
    middleware::authorization::Authenticated,
    project::{
        detail::{Opening, ProjectDetail},
        visitor::{Action, Actions, Likes, ListEntry, TOOK_PART_THANKS, Visitor},
    },
    share::{ShareControl, ShareKind, shared_url},
};

/// How long a description is, in characters of its text, before the page
/// shows only its beginning until it's asked for whole, as orrery's page
/// collapses one.
const COLLAPSE_AT: usize = 1000;

/// The page of the project `target_id`, at `slug`, before it's loaded.
pub struct ProjectPage {
    pub target_id: Ulid,
    pub slug: String,
    /// Whether the page is published.
    pub published: bool,
    /// Whether the page was opened straight after the project was submitted
    /// for review ([`super::NEW_SUBMISSION_QUERY`]), which thanks the
    /// submitter.
    pub new_submission: bool,
}

impl ProjectPage {
    /// The whole page, served at `path`, in the form asked for.
    pub async fn response(
        self,
        user_info: Option<Arc<BasicInfo>>,
        path: String,
        representation: Representation,
    ) -> Result<poem::Response, Error> {
        let user = user_info.as_deref();
        let (can_edit, is_staff) =
            edit_permission(user, DetailPageKind::Project.page(self.target_id)).await?;
        let (project, reviews) = tokio::try_join!(
            ProjectDetail::load(self.target_id, &self.slug, self.published, is_staff),
            shown_reviews(self.target_id),
        )?;
        store_normalized(&project);

        if representation == Representation::Markdown {
            return Ok(markdown_response(
                crate::project::markdown::page(&project, &reviews.reviews, Timestamp::now()),
                &project.page_url(),
            ));
        }

        let page = PageHead {
            title: project.name.clone(),
            description: meta_description(&project),
            image: project.image.clone(),
            canonical: project.page_url(),
            markdown: Some(crate::project::markdown::path(&project.slug)),
            structured_data: Some(json_ld(&crate::project::schema_org::project(
                &project,
                &reviews.reviews,
            ))),
        };
        let head = if project.coverage.is_some() {
            Head::default().with_maplibre()
        } else {
            Head::default()
        };

        let (visitor, featured) = tokio::try_join!(
            Visitor::of(user, &project, can_edit),
            featured_projects(project.project_id),
        )?;
        let content = ProjectPageContent {
            new_submission: self.new_submission
                && can_edit
                && !project.publish_status.is_published(),
            platform: platform_form(&project, &visitor),
            actions: Actions::of(&project, &visitor),
            reviews,
            visitor,
            project,
            can_edit,
            is_staff,
            featured,
            now: Timestamp::now(),
        };

        page_response(content, head, page, path, user_info).await
    }
}

/// Stores the Deltas `project`'s rich text was read as, when it wasn't
/// stored as Deltas yet, so that later readings skip the conversion.
fn store_normalized(project: &ProjectDetail) {
    use crate::{
        peering::LoadStorePeered,
        project::field::{ProjectField, ProjectFieldValue},
    };

    let project_id = project.project_id;
    let normalized = project.normalized.clone();
    if normalized.description.is_none() && normalized.how_to_join.is_none() {
        return;
    }
    tokio::spawn(async move {
        let fields = [
            normalized.description.map(ProjectFieldValue::Description),
            normalized.how_to_join.map(ProjectFieldValue::HowToJoin),
        ];
        for field in fields.into_iter().flatten() {
            let stored = ProjectField {
                project_id,
                field,
                source: None,
            }
            .store()
            .await;
            if let Err(e) = stored {
                tracing::warn!("Failed to save a project's normalized rich text: {e}");
            }
        }
    });
}

/// What the page says it's about, to search engines and the sites it's
/// shared on: its description, cut short; else its goal.
pub fn meta_description(project: &ProjectDetail) -> String {
    let about = summary_of(
        &crate::rich_text::plain_text(&project.description),
        DESCRIPTION_LIMIT,
    );
    if about.is_empty() {
        summary_of(&project.goal, DESCRIPTION_LIMIT)
    } else {
        about
    }
}

/// The page's reviews, as a reader sees them, and how many there are.
pub struct ShownReviews {
    pub reviews: Vec<ReviewForDisplay>,
    pub count: i64,
}

async fn shown_reviews(project_id: Ulid) -> Result<ShownReviews, Error> {
    let cached = cached_project_reviews(project_id).await?;
    Ok(ShownReviews {
        reviews: enrich_reviews(cached.reviews).await?,
        count: cached.count,
    })
}

/// "How to get started" for a project on a platform whose accounts
/// SciStarter credits, when that's how it begins for the visitor.
fn platform_form(project: &ProjectDetail, visitor: &Visitor) -> Option<PlatformAccountForm> {
    let Opening::Platform(platform) = project.opening(visitor.signed_in()) else {
        return None;
    };
    Some(PlatformAccountForm {
        target_id: project.project_id.to_string(),
        platform,
        project_name: project.name.clone(),
        visitor: if visitor.signed_in() {
            PlatformAccountVisitor::SignedIn {
                saved: visitor.platform_username.clone().unwrap_or_default(),
            }
        } else {
            PlatformAccountVisitor::SignedOut {
                return_to: project.path(),
            }
        },
        changing: false,
        outcome: PlatformAccountOutcome::Unsubmitted,
    })
}

/// A project offered as one the visitor may like.
pub struct Featured {
    pub name: String,
    pub href: String,
}

/// The projects SciStarter features now, but `project_id`, in their
/// featured order.
async fn featured_projects(project_id: Ulid) -> Result<Vec<Featured>, Error> {
    let this = project_id.to_string();
    Ok(crate::schedule::Schedule::get_current_featured_items()
        .await?
        .into_iter()
        .filter(|item| item.entity_kind == EntityKind::Project)
        .filter(|item| item.entity_slug != this)
        .map(|item| Featured {
            href: item.link(),
            name: item.name,
        })
        .collect())
}

#[derive(TemplateOnce)]
#[template(path = "pages/project_page_content.stpl.html")]
pub struct ProjectPageContent {
    pub project: ProjectDetail,
    pub visitor: Visitor,

    /// Whether the visitor may edit it, which shows them the way to.
    pub can_edit: bool,
    pub is_staff: bool,

    /// Whether the page thanks the person who just submitted it for review.
    pub new_submission: bool,

    pub actions: Actions,
    pub platform: Option<PlatformAccountForm>,
    pub reviews: ShownReviews,
    pub featured: Vec<Featured>,
    pub now: Timestamp,
}

impl ProjectPageContent {
    fn target_id(&self) -> String {
        self.project.project_id.to_string()
    }

    /// Whether the description is long enough to show only its beginning
    /// until it's asked for whole.
    fn collapses(&self) -> bool {
        crate::rich_text::plain_text(&self.project.description)
            .chars()
            .count()
            > COLLAPSE_AT
    }
}

/// The heart, and how many like the project.
#[derive(TemplateOnce)]
#[template(path = "pages/project_like.stpl.html")]
pub struct LikeButton<'a> {
    pub target_id: &'a str,
    /// The page's path, which signing in to like it comes back to.
    pub path: &'a str,
    pub likes: Likes,
    pub signed_in: bool,
}

/// "Add to my lists": the visitor's lists the project is on, and a way to
/// put it on another.
#[derive(TemplateOnce)]
#[template(path = "pages/project_lists.stpl.html")]
pub struct ListsControl<'a> {
    pub target_id: &'a str,
    pub path: &'a str,
    pub signed_in: bool,
    pub lists: &'a [ListEntry],

    /// Whether it's open, as it is once it's been used.
    pub open: bool,

    /// Why the last change didn't happen.
    pub problem: Option<&'a str>,
}

/// The panel's actions, which change as the visitor joins.
#[derive(TemplateOnce)]
#[template(path = "pages/project_actions.stpl.html")]
pub struct PanelActions<'a> {
    pub project: &'a ProjectDetail,
    pub actions: &'a Actions,
    pub saved: bool,

    /// What the panel says after the visitor has done something there.
    pub note: Option<&'a str>,

    /// Whether it goes in place of the panel's actions out of band (htmx
    /// `hx-swap-oob`), beside a response that's put somewhere else.
    pub out_of_band: bool,
}

impl PanelActions<'_> {
    /// The actions, as a response puts them in place: with the bar along
    /// the window's foot, out of band, offering the same button, for
    /// `project`.
    fn with_bar(self) -> Result<String, sailfish::RenderError> {
        let bar = ProjectBar {
            out_of_band: true,
            ..ProjectBar::of(self.project, self.actions)
        };
        Ok(self.render_once()? + &bar.render_once()?)
    }

    /// The project's Share control.
    fn share(&self) -> ShareControl<'_> {
        let project = self.project;
        ShareControl {
            kind: ShareKind::Project,
            url: shared_url(&project.page_url(), project.updated),
            name: &project.name,
            description: meta_description(project),
            image: &project.image,
            when: None,
            state: None,
            handles: project.handles.clone(),
            target: project.project_id,
        }
    }
}

/// The bar along the window's foot, which offers the panel's button while
/// the panel's is out of sight: the same action, so it changes as the
/// panel's does.
#[derive(TemplateOnce)]
#[template(path = "pages/project_bar.stpl.html")]
pub struct ProjectBar<'a> {
    pub name: &'a str,
    /// What taking part is, the project's task.
    pub task: &'a str,
    pub primary: Option<&'a Action>,

    /// Whether it goes in place of the page's bar out of band (htmx
    /// `hx-swap-oob`), beside the panel's actions.
    pub out_of_band: bool,
}

impl<'a> ProjectBar<'a> {
    /// The bar of `project`, offering the button of `actions`.
    pub fn of(project: &'a ProjectDetail, actions: &'a Actions) -> Self {
        ProjectBar {
            name: &project.name,
            task: project.task.trim(),
            primary: actions.primary.as_ref(),
            out_of_band: false,
        }
    }
}

/// One of the panel's actions: its button, when `primary`, or a link
/// after it. `name` is the project's.
#[derive(TemplateOnce)]
#[template(path = "pages/project_action.stpl.html")]
pub struct ActionLink<'a> {
    pub action: &'a Action,
    pub primary: bool,
    pub name: &'a str,
}

/// What a link that opens in a new tab adds to its words.
#[derive(TemplateOnce)]
#[template(path = "pages/project_external.stpl.html")]
pub struct External;

/// What came of a review just written.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReviewOutcome {
    /// It's saved, and shown to readers unless it's `private`.
    Saved { private: bool },
    /// It isn't, for this reason.
    Refused(String),
}

/// The reviews, and the form that adds one.
#[derive(TemplateOnce)]
#[template(path = "pages/project_reviews.stpl.html")]
pub struct ReviewsSection<'a> {
    pub target_id: &'a str,
    pub path: &'a str,
    pub reviews: &'a [ReviewForDisplay],
    pub count: i64,
    pub signed_in: bool,
    pub outcome: Option<ReviewOutcome>,
}

/// A part of the page, for htmx to swap in.
fn fragment(part: impl TemplateOnce) -> poem::Result<poem::Response> {
    let html = part.render_once().map_err(internal)?;
    Ok(Html(html).into_response())
}

fn internal(e: impl std::fmt::Display) -> poem::Error {
    poem::Error::from_string(e.to_string(), StatusCode::INTERNAL_SERVER_ERROR)
}

fn signed_in(user_info: Option<Arc<BasicInfo>>) -> poem::Result<Arc<BasicInfo>> {
    user_info.ok_or_else(|| {
        poem::Error::from_string("Authentication required", StatusCode::UNAUTHORIZED)
    })
}

/// The project `id` names, when its page is shown to the visitor: what's
/// done on a page is done only to a project whose page the visitor may see.
async fn shown(
    id: &str,
    user: Option<&BasicInfo>,
    session: &poem::session::Session,
) -> poem::Result<(Ulid, Entity)> {
    let project_id: Ulid = id
        .parse()
        .map_err(|_| poem::Error::from_status(StatusCode::NOT_FOUND))?;
    let entity = Entity::shown_target(EntityKind::Project, project_id, user, session).await?;
    Ok((project_id, entity))
}

/// The project and what `user` has done there, as they stand now.
async fn now(
    project_id: Ulid,
    entity: &Entity,
    user: &BasicInfo,
) -> Result<(ProjectDetail, Visitor), Error> {
    let (can_edit, is_staff) =
        edit_permission(Some(user), DetailPageKind::Project.page(project_id)).await?;
    let project =
        ProjectDetail::load(project_id, entity.slug(), entity.publish(), is_staff).await?;
    let visitor = Visitor::of(Some(user), &project, can_edit).await?;
    Ok((project, visitor))
}

/// POST `/-detail/:id/like`: likes the project, or takes the visitor's
/// like back.
#[handler]
pub async fn toggle_like(
    Path(id): Path<String>,
    Authenticated(user_info): Authenticated,
    session: &poem::session::Session,
) -> poem::Result<poem::Response> {
    use common::message::log::{ProjectLikesRequest, ProjectLikesResponse, RatingSetRequest};

    let user = signed_in(user_info)?;
    let (project_id, entity) = shown(&id, Some(&user), session).await?;
    let user_id = user.user_id.to_string();

    // The log service keeps the likes, orrery's and hydra's alike.
    let current: ProjectLikesResponse = request(
        "log.project_likes",
        ProjectLikesRequest {
            project_id: project_id.to_string(),
            user_id: Some(user_id.clone()),
        },
    )
    .await
    .map_err(internal)?;
    let updated: ProjectLikesResponse = request(
        "log.rating_set",
        RatingSetRequest {
            project_id: project_id.to_string(),
            user_id,
            liked: !current.liked,
        },
    )
    .await
    .map_err(internal)?;
    // The count this instance caches is brought up to date at once, so that
    // the page shows the like when it's next loaded here.
    if let Err(e) = super::fresh_like_count(project_id).await {
        tracing::warn!("Couldn't refresh the like count of {project_id}: {e:#}");
    }

    fragment(LikeButton {
        target_id: &id,
        path: &entity.canonical_path(),
        likes: Likes {
            count: updated.count,
            liked: updated.liked,
        },
        signed_in: true,
    })
}

/// What's chosen to add the project to: one of the visitor's lists, by
/// id, or `new`, for a list called `name`.
#[derive(serde::Deserialize)]
pub struct ListChoice {
    list: String,
    #[serde(default)]
    name: String,
}

/// POST `/-detail/:id/lists`: puts the project on a list of the visitor's,
/// making the list first if it's new.
#[handler]
pub async fn add_to_list(
    Path(id): Path<String>,
    Authenticated(user_info): Authenticated,
    session: &poem::session::Session,
    Form(choice): Form<ListChoice>,
) -> poem::Result<poem::Response> {
    use crate::dashboard::lists::{add_entry_for, create_list};

    let user = signed_in(user_info)?;
    let (_, entity) = shown(&id, Some(&user), session).await?;

    let list = if choice.list == "new" {
        match create_list(user.user_id, &choice.name, String::new(), false).await {
            Ok(Some(list)) => Ok(list.list_id),
            Ok(None) => Err("Please name the new list.".to_string()),
            Err(e) => {
                tracing::warn!("Couldn't make a list: {e:#}");
                Err("The list could not be made.".to_string())
            }
        }
    } else {
        choice
            .list
            .parse::<Ulid>()
            .map_err(|_| "Choose a list, or name a new one.".to_string())
    };

    let problem = match list {
        Ok(list) => add_entry_for(user.user_id, list, entity.slug(), String::new())
            .await
            .err()
            .map(|e| e.to_string()),
        Err(problem) => Some(problem),
    };

    lists_after(&id, &entity, &user, problem.as_deref()).await
}

/// POST `/-detail/:id/lists/:list/remove`: takes the project off one of the
/// visitor's lists.
#[handler]
pub async fn remove_from_list(
    Path((id, list)): Path<(String, String)>,
    Authenticated(user_info): Authenticated,
    session: &poem::session::Session,
) -> poem::Result<poem::Response> {
    let user = signed_in(user_info)?;
    let (_, entity) = shown(&id, Some(&user), session).await?;
    let list: Ulid = list
        .parse()
        .map_err(|_| poem::Error::from_status(StatusCode::NOT_FOUND))?;

    let lists = crate::project::visitor::lists(user.user_id, entity.slug())
        .await
        .map_err(internal)?;
    let problem = match lists
        .iter()
        .find(|entry| entry.list_id == list)
        .and_then(|entry| entry.entry_id)
    {
        Some(entry) => crate::dashboard::lists::remove_entry_for(user.user_id, list, entry)
            .await
            .err()
            .map(|e| e.to_string()),
        None => None,
    };

    lists_after(&id, &entity, &user, problem.as_deref()).await
}

/// The lists control once a change has been made, or refused.
async fn lists_after(
    id: &str,
    entity: &Entity,
    user: &BasicInfo,
    problem: Option<&str>,
) -> poem::Result<poem::Response> {
    let lists = crate::project::visitor::lists(user.user_id, entity.slug())
        .await
        .map_err(internal)?;
    fragment(ListsControl {
        target_id: id,
        path: &entity.canonical_path(),
        signed_in: true,
        lists: &lists,
        open: true,
        problem,
    })
}

/// POST `/-detail/:id/join`: records that the visitor has joined the
/// project, as they say, and gives the panel's actions as they are now,
/// with the bar that offers their button.
#[handler]
pub async fn took_part(
    Path(id): Path<String>,
    Authenticated(user_info): Authenticated,
    session: &poem::session::Session,
) -> poem::Result<poem::Response> {
    let user = signed_in(user_info)?;
    let (project_id, entity) = shown(&id, Some(&user), session).await?;

    crate::project::join(user.user_id, &id, JoinSource::Explicit)
        .await
        .map_err(internal)?;

    let (project, visitor) = now(project_id, &entity, &user).await.map_err(internal)?;
    let actions = Actions::of(&project, &visitor);
    let html = PanelActions {
        project: &project,
        actions: &actions,
        saved: visitor.saved,
        note: Some(TOOK_PART_THANKS),
        out_of_band: false,
    }
    .with_bar()
    .map_err(internal)?;
    Ok(Html(html).into_response())
}

#[derive(serde::Deserialize)]
pub struct ReviewForm {
    pub text: String,
    /// A checkbox, absent when it isn't checked: a review is public unless
    /// it's kept private.
    #[serde(default)]
    pub private: bool,
}

/// POST `/-detail/:id/review`: saves the visitor's review, which replaces
/// any they wrote before, and gives the reviews as they are now.
#[handler]
pub async fn write_review(
    Path(id): Path<String>,
    Authenticated(user_info): Authenticated,
    session: &poem::session::Session,
    Form(form): Form<ReviewForm>,
) -> poem::Result<poem::Response> {
    let user = signed_in(user_info)?;
    let (project_id, entity) = shown(&id, Some(&user), session).await?;

    let outcome = if form.text.trim().is_empty() {
        ReviewOutcome::Refused("Please write your review.".into())
    } else {
        // The log service keeps the reviews, orrery's and hydra's alike.
        let stored: Result<ReviewEntry, Error> = request(
            "log.review_set",
            ReviewSetRequest {
                project_id: project_id.to_string(),
                user_id: user.user_id.to_string(),
                text: form.text.clone(),
                private: form.private,
            },
        )
        .await;
        match stored {
            Ok(_) => ReviewOutcome::Saved {
                private: form.private,
            },
            Err(e) => {
                tracing::warn!("Couldn't save a review of {project_id}: {e:#}");
                ReviewOutcome::Refused(
                    "Your review couldn't be saved. Please try again in a moment.".into(),
                )
            }
        }
    };

    let fresh = fresh_project_reviews(project_id).await.map_err(internal)?;
    let reviews = enrich_reviews(fresh.reviews).await.map_err(internal)?;
    fragment(ReviewsSection {
        target_id: &id,
        path: &entity.canonical_path(),
        reviews: &reviews,
        count: fresh.count,
        signed_in: true,
        outcome: Some(outcome),
    })
}

/// What else on the page turns on the visitor's platform account, once
/// they've connected it from the page of `project_id`: in place of the
/// panel's actions and the bar that offers their button, theirs now, which
/// start them on the project; and in
/// place of the project's own "how to join", nothing, since the platform
/// block says how. The page left that out already if their account
/// `was_connected`, and they've changed it.
pub async fn after_connecting(
    project_id: Ulid,
    user: &BasicInfo,
    was_connected: bool,
) -> Result<String, Error> {
    let entity = Entity::page_of(EntityKind::Project, project_id)
        .await?
        .ok_or_else(|| anyhow::anyhow!("Project {project_id} has no page"))?;
    let (project, visitor) = now(project_id, &entity, user).await?;
    let actions = Actions::of(&project, &visitor);

    let mut html = PanelActions {
        project: &project,
        actions: &actions,
        saved: visitor.saved,
        note: None,
        out_of_band: true,
    }
    .with_bar()?;
    if !was_connected && !project.how_to_join_html.trim().is_empty() {
        html.push_str(r#"<div id="project-how-to" hx-swap-oob="delete"></div>"#);
    }
    Ok(html)
}

#[cfg(test)]
mod tests {
    use assert2::check;

    use super::*;
    use crate::component::detail_page::{PublishStatus, address::Address};
    use crate::project::{
        detail::tests::{hosted_form, inspector},
        visitor::{Standing, TOOK_PART},
    };

    fn visitor(standing: Standing) -> Visitor {
        Visitor {
            standing,
            likes: Likes {
                count: 43,
                liked: false,
            },
            saved: false,
            may_edit: false,
            lists: Vec::new(),
            platform_username: None,
        }
    }

    fn content(project: ProjectDetail, visitor: Visitor) -> ProjectPageContent {
        ProjectPageContent {
            platform: platform_form(&project, &visitor),
            actions: Actions::of(&project, &visitor),
            reviews: ShownReviews {
                reviews: Vec::new(),
                count: 0,
            },
            visitor,
            project,
            can_edit: false,
            is_staff: false,
            new_submission: false,
            featured: Vec::new(),
            now: "2026-11-25T12:00:00Z".parse().unwrap(),
        }
    }

    #[test]
    fn a_visitor_signed_out_is_asked_before_leaving_for_the_website() {
        let html = content(inspector(), visitor(Standing::SignedOut))
            .render_once()
            .unwrap();

        check!(html.contains(r#"data-open-dialog="project-leaving""#));
        check!(html.contains("You are about to leave SciStarter"));
        check!(html.contains("Off-site Project"));
        check!(html.contains("Connect Your Zooniverse Account"));
        // Signing in to like it, or to list it, comes back to the page.
        check!(html.contains("/login?next=%2Fprojects%2Fartifact-inspector"));
        check!(!html.contains("Edit this project"));
    }

    #[test]
    fn a_visit_is_marked_as_one_for_the_count_of_visits() {
        let html = content(inspector(), visitor(Standing::NotJoined))
            .render_once()
            .unwrap();

        check!(html.contains(
            r#"href="https://www.zooniverse.org/projects/inspector" target="_blank" rel="noopener" data-visit"#
        ));
        check!(html.contains(TOOK_PART));
        check!(!html.contains("project-leaving"));
    }

    #[test]
    fn a_connected_account_leaves_the_project_how_to_join_unsaid() {
        let mut project = inspector();
        project.how_to_join_html = "<p>Sign up at Zooniverse.</p>".into();
        let mut connected = visitor(Standing::NotJoined);
        connected.platform_username = Some("stargazer".into());

        let html = content(project.clone(), connected).render_once().unwrap();
        check!(html.contains("Start Artifact InSPECtor"));
        check!(!html.contains("Sign up at Zooniverse."));

        let html = content(project, visitor(Standing::NotJoined))
            .render_once()
            .unwrap();
        check!(html.contains(r#"id="project-how-to""#));
    }

    #[test]
    fn a_hosted_project_offers_its_form() {
        let mut project = inspector();
        project.platform = None;
        project.form = Some(hosted_form());

        let html = content(project, visitor(Standing::NotJoined))
            .render_once()
            .unwrap();

        check!(html.contains(r#"href="/form/inspector""#));
        check!(html.contains("SciStarter Hosted Project"));
        check!(html.contains("Click the <strong>Participate</strong> button"));
    }

    #[test]
    fn an_editor_is_shown_the_way_to_the_form_and_the_projects_standing() {
        let mut page = content(inspector(), visitor(Standing::NotJoined));
        page.can_edit = true;

        let html = page.render_once().unwrap();

        check!(html.contains(r#"href="/projects/artifact-inspector/edit""#));
        check!(html.contains(r#"<p class="project__state">Project status: Active</p>"#));
        check!(!html.contains("status-label"));
    }

    #[test]
    fn an_unpublished_page_says_so_above_its_title() {
        let mut project = inspector();
        project.publish_status = PublishStatus::NotYetPublished;
        let html = content(project.clone(), visitor(Standing::NotJoined))
            .render_once()
            .unwrap();
        check!(html.contains(r#"<p class="detail__status status-label">Not yet published</p>"#));

        project.publish_status = PublishStatus::Unpublished;
        let html = content(project, visitor(Standing::NotJoined))
            .render_once()
            .unwrap();
        check!(html.contains(r#"<p class="detail__status status-label">Not published</p>"#));
    }

    #[test]
    fn a_place_at_an_address_is_a_line_to_each_part_with_its_notes() {
        let mut project = inspector();
        project.location = crate::project::location::Where::At {
            address: "Leiden".into(),
        };
        project.address = Address {
            name: "Hortus Botanicus".into(),
            street: "Rapenburg 73".into(),
            city: "Leiden".into(),
            country: "The Netherlands".into(),
            ..Default::default()
        };
        project.location_note = "Meet at the gate.".into();

        let html = content(project, visitor(Standing::SignedOut))
            .render_once()
            .unwrap();

        check!(
            html.contains("<p>Hortus Botanicus<br>Rapenburg 73<br>Leiden<br>The Netherlands</p>")
        );
        check!(html.contains(r#"<p class="detail__note">Meet at the gate.</p>"#));
    }

    #[test]
    fn a_project_that_has_ended_says_so_over_its_picture() {
        let mut project = inspector();
        project.end = Some("2026-11-01T00:00:00Z".parse().unwrap());

        let html = content(project, visitor(Standing::SignedOut))
            .render_once()
            .unwrap();

        check!(html.contains("This project has ended"));
    }

    #[test]
    fn a_long_description_is_shown_in_part_until_asked_for() {
        let mut project = inspector();
        project.description = "word ".repeat(COLLAPSE_AT / 5 + 1);

        let html = content(project, visitor(Standing::SignedOut))
            .render_once()
            .unwrap();

        check!(html.contains("project__collapsible"));
        check!(html.contains("See more"));
    }

    /// Where and who are told over the description as the event page tells
    /// them, each by its icon; the description is the details.
    #[test]
    fn where_and_who_are_told_as_on_an_events_page() {
        let html = content(inspector(), visitor(Standing::SignedOut))
            .render_once()
            .unwrap();
        let at = |text: &str| html.find(text).unwrap();

        check!(html.contains("&larr;</span> Project Finder</a>"));
        check!(!html.contains("<dt>Where</dt>"));
        check!(at("<dt>Task</dt>") < at("Global, anywhere on the planet"));
        check!(at("Global, anywhere on the planet") < at("<p>Ages 18 and older</p>"));
        check!(at("<p>Ages 18 and older</p>") < at("<h2>Details</h2>"));
        check!(html.matches(r#"<div class="detail__fact">"#).count() == 2);
    }

    #[test]
    fn the_rows_link_their_choices_to_the_finder() {
        let html = content(inspector(), visitor(Standing::SignedOut))
            .render_once()
            .unwrap();

        check!(html.contains(r#"href="/finder?topic=astronomy-space""#));
        check!(!html.contains("<dt>Who can participate</dt>"));
        check!(html.contains("<dd>September 30, 2026"));
        check!(html.contains(
            r#"<a href="https://www.zooniverse.org/projects/inspector" target="_blank" rel="noopener" data-visit>Artifact InSPECtor</a>"#
        ));
        check!(!html.contains("Ideal age group"));
        check!(!html.contains("Show edit history"));

        let mut page = content(inspector(), visitor(Standing::SignedOut));
        page.is_staff = true;
        check!(page.render_once().unwrap().contains("Show edit history"));
    }

    #[test]
    fn the_description_is_cut_for_previews_else_the_goal_is_given() {
        let mut project = inspector();
        project.description = String::new();
        check!(meta_description(&project) == project.goal);

        project.description = "word ".repeat(60);
        let description = meta_description(&project);
        check!(description.ends_with('…'));
        check!(description.chars().count() <= DESCRIPTION_LIMIT);
    }

    #[test]
    fn a_review_kept_private_is_thanked_for_as_one() {
        let html = ReviewsSection {
            target_id: "01JN83CEPG945JDYRZAJT1BQRW",
            path: "/projects/artifact-inspector",
            reviews: &[],
            count: 0,
            signed_in: true,
            outcome: Some(ReviewOutcome::Saved { private: true }),
        }
        .render_once()
        .unwrap();

        check!(html.contains("Reviews (0)"));
        check!(html.contains("which is kept private"));
        check!(html.contains(r#"hx-post="/-detail/01JN83CEPG945JDYRZAJT1BQRW/review""#));

        let html = ReviewsSection {
            signed_in: false,
            outcome: None,
            ..ReviewsSection {
                target_id: "01JN83CEPG945JDYRZAJT1BQRW",
                path: "/projects/artifact-inspector",
                reviews: &[],
                count: 0,
                signed_in: true,
                outcome: None,
            }
        }
        .render_once()
        .unwrap();
        check!(!html.contains("<form"));
        check!(html.contains("/login?next=%2Fprojects%2Fartifact-inspector"));
    }

    #[test]
    fn a_list_the_project_is_on_offers_to_take_it_off() {
        let on = Ulid::from_string("01JN83CEPG945JDYRZAJT1BQRA").unwrap();
        let off = Ulid::from_string("01JN83CEPG945JDYRZAJT1BQRB").unwrap();
        let lists = [
            ListEntry {
                list_id: on,
                name: "Stars".into(),
                entry_id: Some(Ulid::nil()),
            },
            ListEntry {
                list_id: off,
                name: "Oceans".into(),
                entry_id: None,
            },
        ];

        let html = ListsControl {
            target_id: "01JN83CEPG945JDYRZAJT1BQRW",
            path: "/projects/artifact-inspector",
            signed_in: true,
            lists: &lists,
            open: true,
            problem: Some("Please name the new list."),
        }
        .render_once()
        .unwrap();

        check!(html.contains("On my lists"));
        check!(html.contains(&format!("/lists/{on}/remove")));
        check!(!html.contains(&format!("/lists/{off}/remove")));
        check!(html.contains(&format!(r#"<option value="{off}">Oceans</option>"#)));
        check!(!html.contains(&format!(r#"<option value="{on}">"#)));
        check!(html.contains(" open>"));
        check!(html.contains("Please name the new list."));
    }

    #[test]
    fn the_bar_offers_the_panels_button_and_follows_it() {
        let project = inspector();
        let html = content(project.clone(), visitor(Standing::NotJoined))
            .render_once()
            .unwrap();
        let bar = &html[html.find(r#"id="project-bar""#).unwrap()..];
        check!(bar.contains(r#"<p class="detail__bar-title">Artifact InSPECtor</p>"#));
        check!(bar.contains(&format!(
            r#"<p class="detail__bar-line">{}</p>"#,
            project.task.trim()
        )));
        check!(bar.contains(r#"class="detail__primary""#));
        check!(!bar.contains("hx-swap-oob"));

        // Beside the panel's actions, it takes the page's bar's place, and
        // offers what the panel now does.
        let mut connected = visitor(Standing::Joined);
        connected.platform_username = Some("stargazer".into());
        let actions = Actions::of(&project, &connected);
        let html = PanelActions {
            project: &project,
            actions: &actions,
            saved: false,
            note: None,
            out_of_band: false,
        }
        .with_bar()
        .unwrap();
        let bar = &html[html.find(r#"id="project-bar""#).unwrap()..];
        check!(bar.contains(r#"hx-swap-oob="true""#));
        check!(bar.contains("Start Artifact InSPECtor"));
    }

    #[test]
    fn a_bar_with_nothing_to_offer_is_there_to_be_swapped() {
        let html = ProjectBar {
            name: "Birds",
            task: "Count birds",
            primary: None,
            out_of_band: true,
        }
        .render_once()
        .unwrap();
        check!(html.contains(r#"id="project-bar""#));
        check!(!html.contains("detail__primary"));
        check!(!html.contains("Count birds"));
    }

    #[test]
    fn connecting_replaces_the_panels_actions_out_of_band() {
        let mut connected = visitor(Standing::Joined);
        connected.platform_username = Some("stargazer".into());
        let project = inspector();
        let actions = Actions::of(&project, &connected);

        let html = PanelActions {
            project: &project,
            actions: &actions,
            saved: false,
            note: None,
            out_of_band: true,
        }
        .render_once()
        .unwrap();

        check!(html.trim_start().starts_with(
            r#"<div class="project__actions" id="project-actions" hx-swap-oob="true">"#
        ));
        check!(html.contains(r#"class="detail__primary" href="https://www.zooniverse.org/projects/inspector" target="_blank" rel="noopener" data-visit>Start Artifact InSPECtor"#));
        check!(html.contains("You have joined this project!"));
        check!(!html.contains(TOOK_PART));
    }
}
