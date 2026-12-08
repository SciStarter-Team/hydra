pub mod bookmarks;
pub mod email_addresses;
pub mod entity_messages;
pub mod entity_summary;
pub mod interests;
pub mod link_tokens;
pub mod lists;
pub mod main;
pub mod messages;
pub mod owned;
pub mod places;
pub mod profile;
pub mod settings;
pub mod visited;

use std::collections::HashMap;
use std::time::Duration;

use anyhow::Error;
use common::message::dashboard::{EntitySummary, EntitySummaryKind};
use common::message::user::{
    EntityCountsRequest, EntityCountsResponse, JoinCount, JoinCountsByProjectsResponse,
    ProgramStatusRequest, ProgramStatusResponse,
};
use common::shared::db;
use common::timestring::TimeString;
use poem::{Endpoint, EndpointExt, Route, get, post};
use sailfish::TemplateOnce;

use crate::dashboard::entity_summary::entity_link;
use crate::local_time::{Clocks, TimeFormat, zoned_time_range};
use crate::middleware::authorization::AuthOnly;
use crate::middleware::rate_limit::{RateLimitConfig, RateLimitMiddleware};

/// Whether `user_id` is an Ambassador now, by the directory's own definition,
/// which certificates and resource access ask too. The dashboard's Ambassador
/// settings and its link to the Ambassador profile are for them alone.
pub async fn is_ambassador(user_id: ulid::Ulid) -> Result<bool, Error> {
    let status: ProgramStatusResponse = common::service::request(
        "user.certificates.program_status",
        ProgramStatusRequest { user_id },
    )
    .await?;

    Ok(status.is_ambassador)
}

/// Items per page in the paginated dashboard/profile entity sections.
pub const SECTION_PAGE_SIZE: usize = 6;

/// Clamp a requested page number against the item count, returning
/// `(page, pages)`. There is always at least one page, so an empty
/// section renders its empty text rather than a phantom pager.
pub fn clamp_page(total: usize, page: usize) -> (usize, usize) {
    let pages = total.div_ceil(SECTION_PAGE_SIZE).max(1);
    (page.min(pages - 1), pages)
}

/// Previous/next controls for a paginated section. `endpoint` is the
/// HTMX fragment URL (page number appended as a query parameter) and
/// `target` is the DOM id of the section container being swapped.
#[derive(TemplateOnce)]
#[template(path = "dashboard/_partials/pager.stpl.html")]
pub struct Pager {
    pub page: usize,
    pub pages: usize,
    pub endpoint: String,
    pub target: String,
}

/// One page of a card-grid section (joined, saves, events, owned
/// grids on the profile page), swapped in place by its pager.
#[derive(TemplateOnce)]
#[template(path = "dashboard/_partials/entity_grid_section.stpl.html")]
pub struct EntityGridSection {
    pub target: String,
    pub items: Vec<EntityCardModel>,
    pub empty_text: String,
    pub pager: Pager,
    /// Sent out of band, in place of the section the page shows.
    pub oob: bool,
}

impl EntityGridSection {
    /// The section, to be sent out of band.
    pub fn out_of_band(self) -> EntityGridSection {
        EntityGridSection { oob: true, ..self }
    }
}

pub fn entity_grid_section(
    summaries: &[EntitySummary],
    page: usize,
    endpoint: &str,
    target: &str,
    empty_text: &str,
) -> EntityGridSection {
    let (page, pages) = clamp_page(summaries.len(), page);
    let items = summaries
        .iter()
        .skip(page * SECTION_PAGE_SIZE)
        .take(SECTION_PAGE_SIZE)
        .map(EntityCardModel::from_summary)
        .collect();
    EntityGridSection {
        target: target.to_string(),
        items,
        empty_text: empty_text.to_string(),
        pager: Pager {
            page,
            pages,
            endpoint: endpoint.to_string(),
            target: target.to_string(),
        },
        oob: false,
    }
}

/// The user's owned projects and events (in that order), resolved to
/// summaries.
pub async fn fetch_owned(
    user_id_str: &str,
) -> Result<(Vec<EntitySummary>, Vec<EntitySummary>), Error> {
    let ids = owned_entity_ids(user_id_str).await;
    let summaries = entity_summary::lookup_batch(&ids).await?;
    Ok(summaries
        .into_iter()
        .partition(|s| s.kind == EntitySummaryKind::Project))
}

/// The projects the user has joined, resolved to summaries.
pub async fn fetch_joined(user_id_str: &str) -> Result<Vec<EntitySummary>, Error> {
    let ids: Vec<String> =
        common::service::request("user.joins.list_by_user_id", user_id_str.to_string())
            .await
            .unwrap_or_default();
    entity_summary::lookup_batch(&ids).await
}

/// The user's bookmarked projects and events (in that order), resolved
/// to summaries.
pub async fn fetch_bookmarked(
    user_id_str: &str,
) -> Result<(Vec<EntitySummary>, Vec<EntitySummary>), Error> {
    let ids: Vec<String> =
        common::service::request("user.bookmarks.list_by_user", user_id_str.to_string())
            .await
            .unwrap_or_default();
    let summaries = entity_summary::lookup_batch(&ids).await?;
    Ok(summaries
        .into_iter()
        .partition(|s| s.kind == EntitySummaryKind::Project))
}

/// How many people have joined each of a set of projects.
#[derive(Default)]
pub struct ProjectJoinCounts {
    /// When hydra became the primary server, which each
    /// [`JoinCount::since_primary`] counts from.
    pub primary_since: Option<TimeString>,
    pub by_project: HashMap<String, JoinCount>,
}

/// How many people have joined each of these projects, tolerating failure
/// as [`entity_counts`] does.
pub async fn join_counts(project_ids: &[String]) -> ProjectJoinCounts {
    try_join_counts(project_ids).await.unwrap_or_default()
}

/// How many people have joined each of these projects, or why user-service
/// could not say.
pub async fn try_join_counts(project_ids: &[String]) -> Result<ProjectJoinCounts, Error> {
    if project_ids.is_empty() {
        return Ok(ProjectJoinCounts::default());
    }

    let response = common::service::request::<JoinCountsByProjectsResponse>(
        "user.joins.count_by_projects",
        EntityCountsRequest {
            entity_ids: project_ids.to_vec(),
        },
    )
    .await?;

    Ok(ProjectJoinCounts {
        primary_since: response.primary_since,
        by_project: response.counts.into_iter().collect(),
    })
}

/// Fetch per-entity engagement counts from the given user-service
/// endpoint, tolerating failure (missing entries simply read as zero).
pub async fn entity_counts(endpoint: &'static str, entity_ids: &[String]) -> HashMap<String, i64> {
    if entity_ids.is_empty() {
        return HashMap::new();
    }
    let response: EntityCountsResponse = match common::service::request(
        endpoint,
        EntityCountsRequest {
            entity_ids: entity_ids.to_vec(),
        },
    )
    .await
    {
        Ok(response) => response,
        Err(_) => return HashMap::new(),
    };
    response.counts.into_iter().collect()
}

/// The ids of every project and event the user is named an editor of, read
/// from the page-editor tables that the entity sync and the detail-page
/// editor management maintain. These are the user's own pages; others they
/// may edit (as staff, or through an exchange they run) are not listed, as
/// [`crate::edit_access`] explains. Failures read as "none owned" so
/// dashboard pages still render if the database is unavailable.
pub async fn owned_entity_ids(user_id_str: &str) -> Vec<String> {
    let projects = sqlx::query_scalar!(
        r#"SELECT "project_id" FROM "project_page_editors" WHERE "user_id" = ?"#,
        user_id_str
    )
    .fetch_all(db())
    .await
    .unwrap_or_default();

    let events = sqlx::query_scalar!(
        r#"SELECT "event_id" FROM "event_page_editors" WHERE "user_id" = ?"#,
        user_id_str
    )
    .fetch_all(db())
    .await
    .unwrap_or_default();

    projects.into_iter().chain(events).collect()
}

/// Card-sized view of a project or event, shared by the dashboard panels
/// (overview, owned, bookmarks, lists, profile).
pub struct EntityCardModel {
    /// The entity ULID (string form), used to build management links such
    /// as the owned-entity message inbox.
    pub id: String,
    pub kind: EntitySummaryKind,
    pub name: String,
    pub link: String,
    pub image: Option<String>,
    pub status: String,
    pub created: String,
    pub begin: Option<String>,
    pub end: Option<String>,
    /// The time zone `begin` and `end` are told in: the event's venue's.
    pub zone: Option<jiff::tz::TimeZone>,
}

impl EntityCardModel {
    pub fn from_summary(summary: &EntitySummary) -> Self {
        Self {
            id: summary.id.to_string(),
            kind: summary.kind,
            name: summary.name.clone(),
            link: entity_link(summary),
            image: summary.image.clone(),
            status: summary.status.clone(),
            created: summary.created.clone(),
            begin: summary.begin.clone(),
            end: summary.end.clone(),
            zone: summary
                .zone
                .as_deref()
                .and_then(|name| jiff::tz::TimeZone::get(name).ok()),
        }
    }

    pub fn kind_label(&self) -> &'static str {
        match self.kind {
            EntitySummaryKind::Project => "Project",
            EntitySummaryKind::Event => "Event",
        }
    }
}

pub fn routes() -> impl Endpoint {
    // Per-IP write limits for direct messaging — the legitimate way to put a
    // topic in someone else's inbox. Conservative to deter mass DM spam.
    let send_limit = RateLimitConfig::new(10, Duration::from_secs(300))
        .with_error_message("Too many messages. Please wait a few minutes before sending again.");
    let reply_limit = RateLimitConfig::new(20, Duration::from_secs(300))
        .with_error_message("Too many replies. Please wait a few minutes before replying again.");

    Route::new()
        .at("/", get(main::page))
        .at("/section/:section", get(main::section))
        .at("/visited/:project_id/joined", post(visited::said_joined))
        .at(
            "/visited/:project_id/declined",
            post(visited::said_declined),
        )
        .at("/emails", post(email_addresses::add))
        .at("/emails/remove", post(email_addresses::remove))
        .at("/emails/confirm", post(email_addresses::confirm))
        .at("/link-tokens", post(link_tokens::add))
        .at("/link-tokens/delete", post(link_tokens::delete))
        .at("/profile/section/:section", get(profile::section))
        .at("/owned", get(owned::page))
        .at(
            "/owned/:entity_id/broadcast",
            get(entity_messages::broadcast),
        )
        .at("/owned/:entity_id/messages", get(entity_messages::inbox))
        .at(
            "/owned/:entity_id/messages/:topic_id",
            get(entity_messages::thread),
        )
        .at("/lists", get(lists::page).post(lists::create))
        .at("/lists/:list_id/update", post(lists::update))
        .at("/lists/:list_id/delete", post(lists::delete))
        .at("/lists/:list_id/entries", post(lists::add_entry))
        .at(
            "/lists/:list_id/entries/:entry_id/remove",
            post(lists::remove_entry),
        )
        .at(
            "/lists/:list_id/entries/:entry_id/note",
            post(lists::set_entry_note),
        )
        .at(
            "/lists/:list_id/entries/:entry_id/published",
            post(lists::set_entry_published),
        )
        .at("/lists/:list_id/share", post(lists::share))
        .at("/lists/:list_id/unshare", post(lists::unshare))
        .at("/bookmarks", get(bookmarks::page))
        .at("/messages", get(messages::page))
        .at("/messages/compose", get(messages::compose))
        .at(
            "/messages/send",
            post(messages::send).with(RateLimitMiddleware::new(send_limit)),
        )
        .at("/messages/:topic_id", get(messages::thread))
        .at(
            "/messages/:topic_id/reply",
            post(messages::reply).with(RateLimitMiddleware::new(reply_limit)),
        )
        .at("/messages/:topic_id/discard", post(messages::discard))
        .at("/profile", get(profile::page))
        .at("/interests", get(interests::page).post(interests::save))
        .at("/places", get(places::page).post(places::add))
        .at("/places/:place_id/delete", post(places::delete))
        .at("/settings", get(settings::page))
        .at("/settings/general", post(settings::save_general))
        .at("/settings/ambassador", post(settings::save_ambassador))
        // Every route here is somebody's own dashboard --- there is nothing
        // public under /dashboard, and a shared list is read through its own
        // page rather than the owner's editor. Anonymous requests redirect to
        // the login page carrying `next`, instead of each handler failing its
        // own way.
        .with(AuthOnly)
}
