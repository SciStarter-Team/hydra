use std::sync::Arc;
use std::time::Duration;

use anyhow::Error;
use common::{
    linked_platform::LinkedPlatform,
    message::{
        dashboard::{UserProfile, UserProfileUpdate},
        log::{
            LastChangedRequest, LastChangedResponse, ProjectLikesRequest, ProjectLikesResponse,
            ProjectReviewsRequest, ProjectReviewsResponse, ReviewEntry, ReviewKeptPrivateRequest,
            SharePlatform,
        },
        user::{
            BasicInfo, BookmarkCreateRequest, BookmarkCreateResponse, BookmarkDeleteRequest,
            JoinSource, UserDisplayInfoBatchRequest, UserDisplayInfoBatchResponse,
        },
    },
    service::{log_share, request},
    shared::db,
    timestring::TimeString,
};
use poem::{
    IntoResponse, handler,
    session::Session,
    web::{Form, Html, Path, Query, RealIp},
};
use sailfish::TemplateOnce;
use std::collections::HashMap;
use ulid::Ulid;

use crate::component::Component;
use crate::indexing::Directive;
use crate::lazy_cache::{LazyCached, get_cached};
use crate::local_time::{TimeFormat, local_time};
use crate::middleware::analytics::{Device, Interaction};
use crate::middleware::authorization::Authenticated;
use crate::project::linked_platform::{NamedAccount, name_account};

pub mod address;
pub mod event;
pub mod events;
pub mod interested;
pub mod link;
pub mod linked;
pub mod markdown;
pub mod name;
pub mod parent;
pub mod project;
pub mod sign_in;

const DOMAIN: &str = env!("DOMAIN");

/// The query a project's or an event's page is opened with straight after
/// it is submitted for review, which thanks its submitter, as orrery's
/// `?new=true` does.
pub const NEW_SUBMISSION_QUERY: &str = "new=true";

/// Whether `req` opens a page straight after it was submitted for review.
pub fn is_new_submission(req: &poem::Request) -> bool {
    req.uri()
        .query()
        .is_some_and(|query| query.split('&').any(|pair| pair == NEW_SUBMISSION_QUERY))
}

// ---------------------------------------------------------------------------
// Enums
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DetailPageKind {
    Project,
    Event,
}

/// Whether the viewer may edit the page, and whether as staff.
async fn edit_permission(
    user: Option<&BasicInfo>,
    page: crate::edit_access::Page,
) -> Result<(bool, bool), Error> {
    let Some(user) = user else {
        return Ok((false, false));
    };

    let editor = crate::edit_access::Editor::from(user);
    Ok((
        crate::edit_access::may_edit(page, editor).await?,
        editor.is_staff,
    ))
}

impl DetailPageKind {
    /// The page of this kind that `target` names, as edit access knows it.
    pub fn page(self, target: Ulid) -> crate::edit_access::Page {
        match self {
            DetailPageKind::Project => crate::edit_access::Page::Project(target),
            DetailPageKind::Event => crate::edit_access::Page::Event(target),
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Project => "project",
            Self::Event => "event",
        }
    }
}

// ---------------------------------------------------------------------------
// Display structs
// ---------------------------------------------------------------------------

/// Review enriched with user display information for template rendering.
#[derive(Debug, Clone)]
pub struct ReviewForDisplay {
    pub user_id: String,
    /// Who wrote it: their handle, else [`UNNAMED_AUTHOR`].
    pub author: String,
    /// Whether the author's profile is public, which their name links to.
    pub public: bool,
    pub user_image: String,
    /// As the author wrote it, in Markdown.
    pub text: String,
    pub when: TimeString,
}

/// What a review's author without a handle is called, as orrery calls one.
pub const UNNAMED_AUTHOR: &str = "A SciStarter member";

/// The most reviews a page shows, as orrery's shows them.
pub const REVIEWS_SHOWN: usize = 5;

impl ReviewForDisplay {
    /// What it says, as HTML that's safe to show.
    pub fn html(&self) -> String {
        crate::rich_text::html(self.text.trim())
    }

    /// The day it was written, as the page and its Markdown say it.
    pub fn day(&self) -> String {
        self.when
            .parse::<jiff::Timestamp>()
            .map(long_date)
            .unwrap_or_default()
    }
}

/// A day as the detail pages and their Markdown write it, in UTC:
/// "November 11, 2026".
pub fn long_date(at: jiff::Timestamp) -> String {
    at.strftime("%B %-d, %Y").to_string()
}

// ---------------------------------------------------------------------------
// What the pages cache
// ---------------------------------------------------------------------------

/// When a page last changed, cached on each frontend instance.
#[derive(Clone)]
struct LastChanged {
    target_id: Ulid,
}

impl LazyCached for LastChanged {
    fn cache_key(&self) -> String {
        format!("last_changed:{}", self.target_id)
    }

    fn max_age(&self) -> Duration {
        Duration::from_secs(3600)
    }

    async fn fetch_fresh(&self) -> Result<String, Error> {
        let resp: LastChangedResponse = request(
            "log.last_changed",
            LastChangedRequest {
                targets: vec![self.target_id],
            },
        )
        .await?;
        Ok(resp
            .changes
            .into_iter()
            .next()
            .map(|change| change.when.to_string())
            .unwrap_or_default())
    }
}

/// When the page of `target_id` last changed, as the log records it, else
/// when it was `created`.
pub(crate) async fn last_updated(
    target_id: Ulid,
    created: &str,
) -> Result<Option<jiff::Timestamp>, Error> {
    let changed = get_cached(&LastChanged { target_id }).await?;
    let when = if changed.is_empty() {
        created
    } else {
        &changed
    };
    Ok(when.parse().ok())
}

/// How long the frontend holds a cached per-project like count / review list
/// before a background refresh. The log-service stays authoritative; this just
/// reduces read traffic so the frontends scale horizontally.
const ENGAGEMENT_CACHE_MAX_AGE: Duration = Duration::from_secs(600);

/// Per-project like count, cached on each frontend instance.
#[derive(Clone)]
struct LikeCount {
    target_id: Ulid,
}

impl LazyCached for LikeCount {
    fn cache_key(&self) -> String {
        format!("like_count:{}", self.target_id)
    }

    fn max_age(&self) -> Duration {
        ENGAGEMENT_CACHE_MAX_AGE
    }

    async fn fetch_fresh(&self) -> Result<String, Error> {
        let resp: ProjectLikesResponse = request(
            "log.project_likes",
            ProjectLikesRequest {
                project_id: self.target_id.to_string(),
                user_id: None,
            },
        )
        .await?;
        Ok(resp.count.to_string())
    }
}

/// The cached like count for a target (project or event).
pub(crate) async fn cached_like_count(target_id: Ulid) -> Result<i64, Error> {
    Ok(get_cached(&LikeCount { target_id })
        .await?
        .parse()
        .unwrap_or(0))
}

/// The like count of a target as it is now, cached in place of what was,
/// for a page that's just been liked.
pub(crate) async fn fresh_like_count(target_id: Ulid) -> Result<i64, Error> {
    Ok(crate::lazy_cache::get_fresh(&LikeCount { target_id })
        .await?
        .parse()
        .unwrap_or(0))
}

/// Whether a specific user has liked a target. Always fetched live (per-user
/// state is not shared-cacheable), so only costs a request for logged-in users.
pub(crate) async fn user_has_liked(target_id: Ulid, user_id: Ulid) -> Result<bool, Error> {
    let resp: ProjectLikesResponse = request(
        "log.project_likes",
        ProjectLikesRequest {
            project_id: target_id.to_string(),
            user_id: Some(user_id.to_string()),
        },
    )
    .await?;
    Ok(resp.liked)
}

/// Whether `user_id`'s review of `target_id` is kept private: what their
/// next one, which replaces it, is unless they say otherwise; false when
/// they've written none. Always fetched live, as [`user_has_liked`] is.
pub(crate) async fn review_kept_private(target_id: Ulid, user_id: Ulid) -> Result<bool, Error> {
    request(
        "log.review_kept_private",
        ReviewKeptPrivateRequest {
            project_id: target_id.to_string(),
            user_id: user_id.to_string(),
        },
    )
    .await
}

/// Per-project public reviews (list + count), cached on each frontend instance.
/// We cache the largest list any caller needs and let callers take a prefix.
#[derive(Clone)]
struct ReviewsCache {
    target_id: Ulid,
}

impl LazyCached for ReviewsCache {
    fn cache_key(&self) -> String {
        format!("project_reviews:{}", self.target_id)
    }

    fn max_age(&self) -> Duration {
        ENGAGEMENT_CACHE_MAX_AGE
    }

    async fn fetch_fresh(&self) -> Result<String, Error> {
        let resp: ProjectReviewsResponse = request(
            "log.project_reviews",
            ProjectReviewsRequest {
                project_id: self.target_id.to_string(),
                limit: 10,
            },
        )
        .await?;
        Ok(serde_json::to_string(&resp)?)
    }
}

/// The cached public reviews (list + total public count) for a target.
async fn cached_project_reviews(target_id: Ulid) -> Result<ProjectReviewsResponse, Error> {
    reviews_from(get_cached(&ReviewsCache { target_id }).await?)
}

/// The public reviews of a target as they are now, cached in place of what
/// was, for a page that's just been reviewed.
async fn fresh_project_reviews(target_id: Ulid) -> Result<ProjectReviewsResponse, Error> {
    reviews_from(crate::lazy_cache::get_fresh(&ReviewsCache { target_id }).await?)
}

fn reviews_from(json: String) -> Result<ProjectReviewsResponse, Error> {
    Ok(
        serde_json::from_str(&json).unwrap_or(ProjectReviewsResponse {
            reviews: Vec::new(),
            count: 0,
        }),
    )
}

// ---------------------------------------------------------------------------
// Prepared struct (template)
// ---------------------------------------------------------------------------

/// One organizer contact, for display on the event page (editors only).
#[derive(Debug, Clone)]
pub struct ContactDisplay {
    pub contact_id: String,
    pub name: String,
    pub affiliation: String,
    pub email: String,
    pub phone: String,
    /// The contact form or page staff can reach the contact through.
    pub url: String,
}

/// One non-staff page manager (editor), for display on the event page (editors only).
#[derive(Debug, Clone)]
pub struct ManagerDisplay {
    pub user_id: String,
    pub email: String,
}

/// Whether a page is listed, and, when it isn't, whether it ever was.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PublishStatus {
    Published,
    /// Never published: waiting for review.
    NotYetPublished,
    /// Published once, and taken out of the listings since.
    Unpublished,
}

impl PublishStatus {
    /// The status of a page that is `published` or not, and was ever
    /// published (`published_at` set) or not.
    pub fn of(published: bool, ever_published: bool) -> Self {
        match (published, ever_published) {
            (true, _) => PublishStatus::Published,
            (false, false) => PublishStatus::NotYetPublished,
            (false, true) => PublishStatus::Unpublished,
        }
    }

    pub fn is_published(self) -> bool {
        self == PublishStatus::Published
    }

    /// What the page says of it, as orrery's event page says it.
    pub fn label(self) -> &'static str {
        match self {
            PublishStatus::Published => "Published",
            PublishStatus::NotYetPublished => "Not yet published",
            PublishStatus::Unpublished => "Not published",
        }
    }
}

/// The box a visitor connects their account on a project's platform with,
/// replaced in place as they go. It shows exactly one of the three steps
/// [`PlatformAccountStep`] names.
#[derive(TemplateOnce, Clone)]
#[template(path = "pages/detail_page_platform_account.stpl.html")]
pub struct PlatformAccountForm {
    pub target_id: String,
    pub platform: LinkedPlatform,
    pub project_name: String,
    pub visitor: PlatformAccountVisitor,
    /// Whether a connected visitor has asked to change their username.
    pub changing: bool,
    pub outcome: PlatformAccountOutcome,
}

#[derive(Clone)]
pub enum PlatformAccountVisitor {
    /// Signed in, with the username saved for them on the platform, "" if
    /// none.
    SignedIn { saved: String },
    /// Not signed in. Signing in comes back to `return_to`, the path and
    /// query of the page they are on.
    SignedOut { return_to: String },
}

/// Which of its three states the platform-account box is in.
pub enum PlatformAccountStep<'a> {
    /// Log in to SciStarter first.
    SignedOut { sign_in_url: String },
    /// Name the platform username, starting from `value`. `keep` is the
    /// username already saved, when this is a change of it.
    Naming {
        value: &'a str,
        keep: Option<&'a str>,
    },
    /// Connected as `username`.
    Connected { username: &'a str },
}

impl PlatformAccountForm {
    pub fn step(&self) -> PlatformAccountStep<'_> {
        let saved = match &self.visitor {
            PlatformAccountVisitor::SignedOut { return_to } => {
                return PlatformAccountStep::SignedOut {
                    sign_in_url: format!("/login?next={}", urlencoding::encode(return_to)),
                };
            }
            PlatformAccountVisitor::SignedIn { saved } => saved.as_str(),
        };

        if !saved.is_empty() && !self.changing && !self.outcome.refused() {
            return PlatformAccountStep::Connected { username: saved };
        }

        PlatformAccountStep::Naming {
            value: match &self.outcome {
                PlatformAccountOutcome::Unknown(typed)
                | PlatformAccountOutcome::AlreadyConnected(typed) => typed,
                _ => "",
            },
            keep: (!saved.is_empty()).then_some(saved),
        }
    }

    /// The username `typed`, trimmed, if it's the one already connected.
    pub fn already_connected<'a>(&self, typed: &'a str) -> Option<&'a str> {
        let typed = typed.trim();
        match &self.visitor {
            PlatformAccountVisitor::SignedIn { saved }
                if !typed.is_empty() && saved.trim() == typed =>
            {
                Some(typed)
            }
            _ => None,
        }
    }
}

/// A sign-in / create-account form that sits in a project page, rather than
/// a link to /login. Either way the visitor comes back signed in to the same
/// page, having joined the project. Served at `/-detail/:id/account`, though
/// no page offers it at present.
#[derive(TemplateOnce, Clone)]
#[template(path = "pages/detail_page_inline_auth.stpl.html")]
pub struct InlineAuthForm {
    pub target_id: String,
    /// The project's page, where a signup finished from an emailed link
    /// lands, and the full login page sends a passkey holder back to.
    pub page_path: String,
    pub mode: InlineAuthMode,
    /// The email address typed so far.
    pub email: String,
    /// Whether to offer the newsletter: a protected account never gets it.
    pub offer_newsletter: bool,
    pub problem: Option<InlineAuthProblem>,
    /// Set once a signup has been deferred to the link emailed here.
    pub pending_email: Option<String>,
}

#[derive(Clone, Copy, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InlineAuthMode {
    SignUp,
    SignIn,
}

/// Why the inline form is being shown again.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum InlineAuthProblem {
    WrongPassword,
    EmailTaken,
    PasswordTooShort,
    RateLimited,
    Unavailable,
}

impl InlineAuthProblem {
    pub fn message(self) -> &'static str {
        match self {
            InlineAuthProblem::WrongPassword => "Incorrect email or password.",
            InlineAuthProblem::EmailTaken => {
                "That email address already belongs to a SciStarter account. Sign in instead."
            }
            InlineAuthProblem::PasswordTooShort => {
                "Please choose a password of at least 8 characters."
            }
            InlineAuthProblem::RateLimited => {
                "Too many signup attempts from your network right now. Please try again in an hour."
            }
            InlineAuthProblem::Unavailable => {
                "Something went wrong on our end. Please wait a little while and then try again."
            }
        }
    }
}

/// The shortest password the inline signup accepts, as orrery's does.
const MINIMUM_PASSWORD_LENGTH: usize = 8;

#[derive(Clone, PartialEq, Eq)]
pub enum PlatformAccountOutcome {
    Unsubmitted,
    /// Connected just now, which the box's news of it takes the focus for.
    Saved,
    Blank,
    /// The platform has no account with the username given.
    Unknown(String),
    /// The username given, trimmed, is the one already connected.
    AlreadyConnected(String),
}

impl PlatformAccountOutcome {
    /// Whether the username given was refused, leaving the visitor to try
    /// again.
    pub fn refused(&self) -> bool {
        matches!(
            self,
            PlatformAccountOutcome::Blank
                | PlatformAccountOutcome::Unknown(_)
                | PlatformAccountOutcome::AlreadyConnected(_)
        )
    }
}

// ---------------------------------------------------------------------------
// Include structs for template partials
// ---------------------------------------------------------------------------

/// Whether the visitor saved a page, or can't, not being signed in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SaveState {
    SignedOut,
    NotSaved,
    Saved,
}

impl SaveState {
    /// The state of a visitor `signed_in` or not, who `saved` the page or
    /// not.
    pub fn of(signed_in: bool, saved: bool) -> SaveState {
        match (signed_in, saved) {
            (false, _) => SaveState::SignedOut,
            (true, false) => SaveState::NotSaved,
            (true, true) => SaveState::Saved,
        }
    }
}

/// The Save control of a project's or an event's page, as orrery's
/// `SaveButton` has it: a way to sign in for a visitor who isn't, else a
/// button that saves the page or takes it back.
#[derive(TemplateOnce)]
#[template(path = "pages/detail_page_save_button.stpl.html")]
pub struct SaveButtonInclude<'a> {
    pub state: SaveState,
    pub target_id: &'a str,
    /// The page's path, which signing in comes back to.
    pub page: &'a str,
}

// ---------------------------------------------------------------------------
// Page wrapper (outermost template)
// ---------------------------------------------------------------------------

#[derive(TemplateOnce)]
#[template(path = "pages/detail_page.stpl.html")]
pub struct DetailPageWrapper<C: TemplateOnce> {
    pub head: <crate::component::Head as Component>::Prepared,
    pub layout: crate::component::layout::StandardLayoutPrepared<C>,
    /// What the page tells search engines and the sites it's shared on
    /// about itself.
    pub page: PageHead,
}

/// What a page tells search engines and the sites it's shared on about
/// itself, beside its content: as orrery's detail pages' `HeadMeta`.
pub struct PageHead {
    /// The page's name, bare: its `<title>` adds the site's.
    pub title: String,
    /// What it's about, in plain text; empty when it says nothing.
    pub description: String,
    /// Absolute URL of the page's uploaded image; empty when none was.
    pub image: String,
    /// The page's canonical address, absolute: its share tags', and the
    /// one it declares to [`crate::indexing`].
    pub canonical: String,
    /// The path of the page as Markdown, for the page that has one.
    pub markdown: Option<String>,
    /// The schema.org description of what the page is about, as JSON-LD
    /// that is safe inside a `<script>`; see [`json_ld`].
    pub structured_data: Option<String>,
    /// Whether search engines may index it, which it declares to
    /// [`crate::indexing`].
    pub indexable: bool,
}

/// `value` as JSON-LD to place in a `<script>` element: the characters that
/// could end the element or open markup inside it written as escapes, which
/// JSON reads back as the same characters.
pub fn json_ld(value: &serde_json::Value) -> String {
    value
        .to_string()
        .replace('<', "\\u003c")
        .replace('>', "\\u003e")
        .replace('&', "\\u0026")
}

/// `text` on one line, cut at a word to at most `limit` characters, with an
/// ellipsis to say so: a description for a search result or a link preview,
/// as orrery's `summary_of` cuts one.
pub fn summary_of(text: &str, limit: usize) -> String {
    let words: Vec<&str> = text.split_whitespace().collect();
    let whole = words.join(" ");
    if whole.chars().count() <= limit {
        return whole;
    }

    let mut summary = String::new();
    for word in words {
        let length = summary.chars().count() + usize::from(!summary.is_empty());
        if length + word.chars().count() + 1 > limit {
            break;
        }
        if !summary.is_empty() {
            summary.push(' ');
        }
        summary.push_str(word);
    }
    if summary.is_empty() {
        // One word longer than the limit.
        summary = whole.chars().take(limit.saturating_sub(1)).collect();
    }
    summary.push('…');
    summary
}

/// The longest description a search result or a link preview is given.
pub const DESCRIPTION_LIMIT: usize = 160;

/// Which form of a page a request asks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Representation {
    Html,
    /// The page as Markdown, asked for at its address with `.md` on the end
    /// or by naming `text/markdown` in `Accept`
    /// ([`markdown::prefers_markdown`]).
    Markdown,
}

impl Representation {
    /// The form `req` asks for.
    pub fn of(req: &poem::Request) -> Self {
        let accept = req
            .headers()
            .get(poem::http::header::ACCEPT)
            .and_then(|accept| accept.to_str().ok())
            .unwrap_or("");
        if req.uri().path().ends_with(".md") || markdown::prefers_markdown(accept) {
            Representation::Markdown
        } else {
            Representation::Html
        }
    }
}

/// A page written as Markdown, whose canonical address is `canonical`. A
/// page that answers in either form says it varies by what's accepted.
pub fn markdown_response(markdown: String, canonical: &str) -> Result<poem::Response, Error> {
    let response = poem::Response::builder()
        .content_type("text/markdown; charset=utf-8")
        .header(poem::http::header::VARY, "Accept")
        .body(markdown);
    Ok(Directive::Canonical(url::Url::parse(canonical)?).declared_on(response))
}

/// A whole page in the detail look at `path` (a project's or an event's, or
/// a finder's): `content` in the site's layout, under `head` and what `page`
/// tells others about it.
pub(crate) async fn page_response<C: TemplateOnce>(
    content: C,
    head: crate::component::Head,
    page: PageHead,
    path: String,
    user_info: Option<Arc<BasicInfo>>,
) -> Result<poem::Response, Error> {
    let layout = crate::component::StandardLayout::new(path, content)
        .prepare(user_info)
        .await?;

    let vary = page.markdown.is_some();
    let directive = Directive::of_page(page.indexable, url::Url::parse(&page.canonical)?);
    let mut response = DetailPageWrapper {
        head: head.prepare(None).await?,
        layout,
        page,
    }
    .into_response(None)
    .await?;
    // A page that also answers as Markdown answers by what's accepted.
    if vary {
        response.headers_mut().insert(
            poem::http::header::VARY,
            poem::http::HeaderValue::from_static("Accept"),
        );
    }
    directive.declare(&mut response);
    Ok(response)
}

/// What a hidden project's page says to those who may not edit it, as
/// orrery's `Unavailable` says it.
#[derive(TemplateOnce)]
#[template(path = "pages/detail_unavailable.stpl.html")]
pub struct Unavailable {
    pub name: String,
}

/// The page of `entity`, a hidden project, as it's given to a visitor who
/// may not edit it: that it's unavailable, kept out of search engines.
pub(crate) async fn unavailable_response(
    entity: &crate::entity::Entity,
    user_info: Option<Arc<BasicInfo>>,
) -> Result<poem::Response, Error> {
    let target = entity
        .target()
        .as_ulid()
        .ok_or_else(|| anyhow::anyhow!("The page {} has no target", entity.slug()))?
        .to_string();
    let name = sqlx::query_scalar!("SELECT name FROM projects WHERE project_id = ?", target)
        .fetch_optional(db())
        .await?
        .unwrap_or_default();
    let page = PageHead {
        title: name.clone(),
        description: String::new(),
        image: String::new(),
        canonical: crate::project::detail::page_url(entity.slug()),
        markdown: None,
        structured_data: None,
        indexable: false,
    };
    page_response(
        Unavailable { name },
        crate::component::Head::default(),
        page,
        entity.canonical_path(),
        user_info,
    )
    .await
}

// ---------------------------------------------------------------------------
// What both pages load
// ---------------------------------------------------------------------------

/// The like count of the page `target`, which is cached on each frontend,
/// and whether `user` likes it, which is asked live.
pub(crate) async fn likes(target: Ulid, user: Option<&BasicInfo>) -> Result<(i64, bool), Error> {
    let count = cached_like_count(target).await?;
    let liked = match user {
        Some(user) => user_has_liked(target, user.user_id).await?,
        None => false,
    };
    Ok((count, liked))
}

struct ContactRow {
    contact_id: String,
    name: Option<String>,
    affiliation: Option<String>,
    email: String,
    phone: Option<String>,
    url: Option<String>,
}

/// The organizer contacts of the page `id`, which only its editors are shown.
pub(crate) async fn contacts(kind: DetailPageKind, id: &str) -> Result<Vec<ContactDisplay>, Error> {
    let rows = match kind {
        DetailPageKind::Project => sqlx::query_as!(
            ContactRow,
            r#"SELECT contact_id AS "contact_id!", name, affiliation, email AS "email!", phone, url
                   FROM project_contacts WHERE project_id = ? ORDER BY role"#,
            id
        )
        .fetch_all(db())
        .await?,
        DetailPageKind::Event => sqlx::query_as!(
            ContactRow,
            r#"SELECT contact_id AS "contact_id!", name, affiliation, email AS "email!", phone, url
                   FROM event_contacts WHERE event_id = ? ORDER BY role"#,
            id
        )
        .fetch_all(db())
        .await?,
    };

    Ok(rows
        .into_iter()
        .map(|c| ContactDisplay {
            contact_id: c.contact_id,
            name: c.name.unwrap_or_default(),
            affiliation: c.affiliation.unwrap_or_default(),
            email: c.email,
            phone: c.phone.unwrap_or_default(),
            url: c.url.unwrap_or_default(),
        })
        .collect())
}

// ---------------------------------------------------------------------------
// Review enrichment helper
// ---------------------------------------------------------------------------

/// Attach their authors to reviews, as orrery's `Review.displayable()`
/// does: a review by a protected account, or one that no longer exists, is
/// left out, since a review is free text that routinely identifies whoever
/// wrote it; any other author is named, and linked when their profile is
/// public.
pub(crate) async fn enrich_reviews(
    reviews: Vec<ReviewEntry>,
) -> Result<Vec<ReviewForDisplay>, Error> {
    use common::message::user::{ReviewAuthorsRequest, ReviewAuthorsResponse};

    let user_ids: Vec<Ulid> = reviews
        .iter()
        .filter_map(|r| Ulid::from_string(&r.user_id).ok())
        .collect();

    let authors = if user_ids.is_empty() {
        HashMap::new()
    } else {
        let response: ReviewAuthorsResponse = request(
            "user.info.review_authors",
            ReviewAuthorsRequest { user_ids },
        )
        .await?;
        response
            .authors
            .into_iter()
            .map(|author| (author.user_id.to_string(), author))
            .collect::<HashMap<_, _>>()
    };

    Ok(reviews
        .into_iter()
        .filter_map(|review| {
            let author = authors.get(&review.user_id)?;
            Some(ReviewForDisplay {
                author: if author.handle.trim().is_empty() {
                    UNNAMED_AUTHOR.to_string()
                } else {
                    author.handle.clone()
                },
                public: author.public,
                user_image: author.image.clone(),
                user_id: review.user_id,
                text: review.text,
                when: TimeString::try_from(review.when).unwrap_or_else(|_| TimeString::now()),
            })
        })
        .collect())
}

/// The reviews of `target_id` a reader may read, newest first, at most
/// [`REVIEWS_SHOWN`] of them: as cached, or `fresh`, for a page that's just
/// been reviewed.
pub(crate) async fn displayable_reviews(
    target_id: Ulid,
    fresh: bool,
) -> Result<Vec<ReviewForDisplay>, Error> {
    let listed = if fresh {
        fresh_project_reviews(target_id).await?
    } else {
        cached_project_reviews(target_id).await?
    };
    let complete = listed.reviews.len() as i64 >= listed.count;
    let mut shown = enrich_reviews(listed.reviews).await?;

    // The authors left out took places in the cached list; the rest of the
    // list has the reviews that take theirs.
    if shown.len() < REVIEWS_SHOWN && !complete {
        let all: ProjectReviewsResponse = request(
            "log.project_reviews",
            ProjectReviewsRequest {
                project_id: target_id.to_string(),
                limit: listed.count,
            },
        )
        .await?;
        shown = enrich_reviews(all.reviews).await?;
    }

    shown.truncate(REVIEWS_SHOWN);
    Ok(shown)
}

// ---------------------------------------------------------------------------
// HTMX endpoint handlers
// ---------------------------------------------------------------------------

/// Save a project or an event for later, when the visitor may see its page.
#[handler]
pub async fn save_project(
    Path(id): Path<String>,
    Authenticated(user_info): Authenticated,
    session: &poem::session::Session,
) -> poem::Result<poem::Response> {
    let user = signed_in(user_info)?;
    let page = shown_page(&id, &user, session).await?;

    let _response: BookmarkCreateResponse = request(
        "user.bookmarks.create",
        BookmarkCreateRequest {
            user_id: user.user_id,
            project_id: id.clone(),
        },
    )
    .await
    .map_err(internal_error)?;

    save_button(SaveState::Saved, &id, &page)
}

/// Withdraw a save, when the visitor may see the page saved.
#[handler]
pub async fn unsave_project(
    Path(id): Path<String>,
    Authenticated(user_info): Authenticated,
    session: &poem::session::Session,
) -> poem::Result<poem::Response> {
    let user = signed_in(user_info)?;
    let page = shown_page(&id, &user, session).await?;

    let _removed: bool = request(
        "user.bookmarks.delete",
        BookmarkDeleteRequest {
            user_id: user.user_id,
            project_id: id.clone(),
        },
    )
    .await
    .map_err(internal_error)?;

    save_button(SaveState::NotSaved, &id, &page)
}

/// Checks that `user` may see the page of the project or event `id`, as
/// orrery's `set_saved` asks `Subject::shown`: one they can't see is not
/// found, to save or to withdraw. The path of the page, when it's shown.
async fn shown_page(
    id: &str,
    user: &BasicInfo,
    session: &poem::session::Session,
) -> poem::Result<String> {
    let target = id
        .parse::<Ulid>()
        .map_err(|_| poem::Error::from_status(poem::http::StatusCode::NOT_FOUND))?;
    let entity = crate::entity::Entity::shown_detail_target(target, Some(user), session).await?;
    Ok(entity.canonical_path())
}

fn signed_in(user_info: Option<Arc<BasicInfo>>) -> poem::Result<Arc<BasicInfo>> {
    user_info.ok_or_else(|| {
        poem::Error::from_string(
            "Authentication required",
            poem::http::StatusCode::UNAUTHORIZED,
        )
    })
}

/// The save button of the page at `page`, in `state`.
fn save_button(state: SaveState, target_id: &str, page: &str) -> poem::Result<poem::Response> {
    let html = SaveButtonInclude {
        state,
        target_id,
        page,
    }
    .render_once()
    .map_err(|e| internal_error(e.into()))?;

    Ok(Html(html).into_response())
}

/// Record a social-share button click (fire-and-forget analytics).
///
/// A share is an action, not an external-content clickthrough, so it is logged
/// to the dedicated `share_events` table via [`log_share`] rather than going
/// through the clickthrough pipeline. Called by a `navigator.sendBeacon` from
/// the share controls, so the response body is irrelevant.
#[handler]
pub async fn record_share(
    Authenticated(user_info): Authenticated,
    device: Device,
    interaction: Interaction,
    Path((id, platform)): Path<(String, String)>,
) -> poem::Result<poem::Response> {
    use poem::http::StatusCode;

    let (Ok(target_id), Ok(platform)) = (id.parse::<Ulid>(), platform.parse::<SharePlatform>())
    else {
        return Ok(StatusCode::BAD_REQUEST.into_response());
    };

    if let Err(e) = log_share(
        None,
        target_id,
        platform,
        user_info.as_ref().map(|u| u.user_id),
        String::from(device),
        String::from(interaction),
    )
    .await
    {
        tracing::warn!("Failed to log share event: {e}");
    }

    Ok(StatusCode::NO_CONTENT.into_response())
}

/// Lists modal - show user's lists to add entity to
#[handler]
pub async fn lists_modal(
    Path(id): Path<String>,
    Authenticated(user_info): Authenticated,
) -> poem::Result<poem::Response> {
    let user = user_info.ok_or_else(|| {
        poem::Error::from_string(
            "Authentication required",
            poem::http::StatusCode::UNAUTHORIZED,
        )
    })?;

    let lists = crate::entity_list::EntityList::get_user_lists(user.user_id)
        .await
        .map_err(|e| {
            poem::Error::from_string(e.to_string(), poem::http::StatusCode::INTERNAL_SERVER_ERROR)
        })?;

    #[derive(TemplateOnce)]
    #[template(path = "pages/detail_page_lists_modal.stpl.html")]
    struct ListsModal {
        lists: Vec<crate::entity_list::EntityList>,
        target_id: String,
    }

    let html = ListsModal {
        lists,
        target_id: id,
    }
    .render_once()
    .map_err(|e| {
        poem::Error::from_string(e.to_string(), poem::http::StatusCode::INTERNAL_SERVER_ERROR)
    })?;

    Ok(Html(html).into_response())
}

/// Puts the page `id` on a list of the visitor's, chosen in the lists
/// modal ([`lists_modal`]), which an exchange's project page offers.
#[handler]
pub async fn add_to_list(
    Path(id): Path<String>,
    Authenticated(user_info): Authenticated,
    poem::web::Form(form): poem::web::Form<AddToListForm>,
) -> poem::Result<poem::Response> {
    let user = signed_in(user_info)?;

    // Look up entity slug
    let slug = sqlx::query_scalar!("SELECT slug FROM entities WHERE target = ?", id)
        .fetch_optional(db())
        .await
        .map_err(|e| internal_error(e.into()))?
        .ok_or_else(|| {
            poem::Error::from_string("Entity not found", poem::http::StatusCode::NOT_FOUND)
        })?;

    let list_id = Ulid::from_string(&form.list_id).map_err(|e| {
        poem::Error::from_string(e.to_string(), poem::http::StatusCode::BAD_REQUEST)
    })?;

    crate::dashboard::lists::add_entry_for(user.user_id, list_id, &slug, String::new())
        .await
        .map_err(|e| poem::Error::from_string(e.to_string(), poem::http::StatusCode::FORBIDDEN))?;

    Ok(Html("<div>Added to list!</div>").into_response())
}

#[derive(serde::Deserialize)]
pub struct AddToListForm {
    pub list_id: String,
}

/// The username `user_id` has saved on `platform`, "" if none.
pub(crate) async fn saved_platform_username(
    user_id: Ulid,
    platform: LinkedPlatform,
) -> Result<String, Error> {
    let profile: UserProfile = request("user.profile.get", user_id.to_string()).await?;

    Ok(profile.platform_username(platform).to_string())
}

/// A signed-in visitor's platform-account box on project `id`, as it stands,
/// for a handler to re-render.
///
/// Which platform is the project's to say, not the request's, so the box can
/// only ever name the username the page asks for; and the box is only for a
/// project whose page the visitor may see.
async fn signed_in_platform_account(
    id: &str,
    user_info: Option<Arc<BasicInfo>>,
    session: &Session,
) -> poem::Result<(Arc<BasicInfo>, PlatformAccountForm)> {
    let user = signed_in(user_info)?;

    let project_id: Ulid = id
        .parse()
        .map_err(|_| poem::Error::from_status(poem::http::StatusCode::NOT_FOUND))?;
    crate::entity::Entity::shown_target(
        crate::entity::EntityKind::Project,
        project_id,
        Some(&user),
        session,
    )
    .await?;
    let id_str = project_id.to_string();

    let project = sqlx::query!(
        r#"SELECT name, is_affiliate as "is_affiliate: bool",
                  is_inaturalist as "is_inaturalist: bool"
           FROM projects WHERE project_id = ?"#,
        id_str
    )
    .fetch_optional(db())
    .await
    .map_err(|e| internal_error(e.into()))?
    .ok_or_else(|| poem::Error::from_status(poem::http::StatusCode::NOT_FOUND))?;

    let platform = crate::project::linked_platform::for_project(
        project_id,
        project.is_affiliate,
        project.is_inaturalist,
    )
    .await
    .map_err(internal_error)?
    .ok_or_else(|| poem::Error::from_status(poem::http::StatusCode::NOT_FOUND))?;

    let saved = saved_platform_username(user.user_id, platform)
        .await
        .map_err(internal_error)?;

    let form = PlatformAccountForm {
        target_id: id_str,
        platform,
        project_name: project.name,
        visitor: PlatformAccountVisitor::SignedIn { saved },
        changing: false,
        outcome: PlatformAccountOutcome::Unsubmitted,
    };

    Ok((user, form))
}

fn internal_error(e: Error) -> poem::Error {
    poem::Error::from_string(e.to_string(), poem::http::StatusCode::INTERNAL_SERVER_ERROR)
}

fn render_platform_account(form: PlatformAccountForm) -> poem::Result<poem::Response> {
    let html = form.render_once().map_err(|e| internal_error(e.into()))?;

    Ok(Html(html).into_response())
}

#[derive(serde::Deserialize)]
pub struct PlatformAccountQuery {
    /// Whether to show a connected visitor the form to change their
    /// username, rather than the username they are connected as.
    #[serde(default)]
    change: bool,
}

/// The platform-account box, for a connected visitor who has asked to
/// change their username or has thought better of it.
#[handler]
pub async fn show_platform_account(
    Path(id): Path<String>,
    Authenticated(user_info): Authenticated,
    session: &Session,
    Query(query): Query<PlatformAccountQuery>,
) -> poem::Result<poem::Response> {
    let (_, form) = signed_in_platform_account(&id, user_info, session).await?;

    render_platform_account(PlatformAccountForm {
        changing: query.change,
        ..form
    })
}

#[derive(serde::Deserialize)]
pub struct PlatformAccountSubmission {
    username: String,
}

/// Name the visitor's username on the platform that credits this project.
///
/// The button is always there to press, and says why when there's nothing
/// for it to do: no username, or the one already connected. Saving through `user.profile.save` stamps the connection time, the floor
/// for importing that platform's activity. The name is read, and a
/// Zooniverse login looked up, by [`name_account`]. Once it's saved, the
/// rest of the page that turns on it is replaced out of band
/// ([`project::after_connecting`]).
#[handler]
pub async fn connect_platform_account(
    Path(id): Path<String>,
    Authenticated(user_info): Authenticated,
    session: &Session,
    Form(submission): Form<PlatformAccountSubmission>,
) -> poem::Result<poem::Response> {
    let (user, form) = signed_in_platform_account(&id, user_info, session).await?;
    let was_connected = matches!(
        &form.visitor,
        PlatformAccountVisitor::SignedIn { saved } if !saved.is_empty()
    );

    if let Some(username) = form.already_connected(&submission.username) {
        let outcome = PlatformAccountOutcome::AlreadyConnected(username.to_string());
        return render_platform_account(PlatformAccountForm { outcome, ..form });
    }

    let named = name_account(form.platform, &submission.username).await;

    let outcome = match &named {
        NamedAccount::Blank => PlatformAccountOutcome::Blank,
        NamedAccount::Unknown(username) => PlatformAccountOutcome::Unknown(username.clone()),
        NamedAccount::Named { username, .. } => {
            let _: () = request(
                "user.profile.save",
                UserProfileUpdate::unchanged(user.user_id)
                    .with_platform_username(form.platform, username.clone()),
            )
            .await
            .map_err(internal_error)?;

            named.record(user.user_id).await;

            // Connecting from the project's page is what lets their work on
            // it be credited, which is as good a sign of taking part as there
            // is short of the credit itself.
            crate::project::join(user.user_id, &form.target_id, JoinSource::PlatformConnect)
                .await
                .map_err(internal_error)?;

            let project_id = form
                .target_id
                .parse()
                .map_err(|_| poem::Error::from_status(poem::http::StatusCode::NOT_FOUND))?;
            let mut html = PlatformAccountForm {
                visitor: PlatformAccountVisitor::SignedIn {
                    saved: username.clone(),
                },
                outcome: PlatformAccountOutcome::Saved,
                ..form
            }
            .render_once()
            .map_err(|e| internal_error(e.into()))?;
            html.push_str(
                &project::after_connecting(project_id, &user, was_connected)
                    .await
                    .map_err(internal_error)?,
            );
            return Ok(Html(html).into_response());
        }
    };

    render_platform_account(PlatformAccountForm { outcome, ..form })
}

#[derive(serde::Deserialize)]
pub struct InlineAuthQuery {
    mode: InlineAuthMode,
    #[serde(default)]
    email: String,
}

#[derive(serde::Deserialize)]
pub struct InlineAuthSubmission {
    mode: InlineAuthMode,
    email: String,
    password: String,
    newsletter: Option<bool>,
    #[serde(rename = "cf-turnstile-response")]
    cf_turnstile_response: Option<String>,
}

/// The id and page path of the project an inline sign-in form belongs to.
async fn inline_auth_project(id: &str) -> poem::Result<(Ulid, String)> {
    let project_id: Ulid = id
        .parse()
        .map_err(|_| poem::Error::from_status(poem::http::StatusCode::NOT_FOUND))?;
    let id_str = project_id.to_string();

    let slug = sqlx::query_scalar!(
        r#"SELECT slug FROM entities WHERE target = ? AND kind = 'Project'"#,
        id_str
    )
    .fetch_optional(db())
    .await
    .map_err(|e| {
        poem::Error::from_string(e.to_string(), poem::http::StatusCode::INTERNAL_SERVER_ERROR)
    })?
    .ok_or_else(|| poem::Error::from_status(poem::http::StatusCode::NOT_FOUND))?;

    Ok((project_id, crate::project::detail::path(&slug)))
}

fn render_inline_auth(form: InlineAuthForm) -> poem::Result<poem::Response> {
    let html = form.render_once().map_err(|e| {
        poem::Error::from_string(e.to_string(), poem::http::StatusCode::INTERNAL_SERVER_ERROR)
    })?;

    Ok(Html(html).into_response())
}

/// The page, reloaded signed in.
fn signed_in_response() -> poem::Response {
    poem::Response::builder()
        .header("HX-Refresh", "true")
        .finish()
}

/// Switch a project page's inline form between signing in and signing up,
/// keeping the email address typed so far.
#[handler]
pub async fn inline_auth_form(
    Path(id): Path<String>,
    session: &Session,
    Authenticated(user_info): Authenticated,
    Query(query): Query<InlineAuthQuery>,
) -> poem::Result<poem::Response> {
    if user_info.is_some() {
        return Ok(signed_in_response());
    }

    let (project_id, page_path) = inline_auth_project(&id).await?;

    render_inline_auth(InlineAuthForm {
        target_id: project_id.to_string(),
        page_path,
        mode: query.mode,
        email: query.email,
        offer_newsletter: !crate::auth::signup_will_be_protected(session),
        problem: None,
        pending_email: None,
    })
}

/// Sign in or create an account from a project page's inline form, and
/// reload the page signed in. Anything short of
/// that shows the form again, saying why.
#[handler]
pub async fn inline_auth(
    Path(id): Path<String>,
    session: &Session,
    RealIp(client_ip): RealIp,
    Form(submission): Form<InlineAuthSubmission>,
) -> poem::Result<poem::Response> {
    use crate::auth::{
        PasswordLogin, PasswordSignup, SignupOutcome, log_in_with_password, sign_up_with_password,
    };

    let (project_id, page_path) = inline_auth_project(&id).await?;

    let form = |mode, problem, pending_email| InlineAuthForm {
        target_id: project_id.to_string(),
        page_path: page_path.clone(),
        mode,
        email: submission.email.clone(),
        offer_newsletter: !crate::auth::signup_will_be_protected(session),
        problem,
        pending_email,
    };

    match submission.mode {
        InlineAuthMode::SignIn => {
            match log_in_with_password(
                session,
                submission.email.clone(),
                submission.password,
                Some(page_path.clone()),
            )
            .await
            {
                PasswordLogin::SignedIn(_) => Ok(signed_in_response()),
                PasswordLogin::Refused => render_inline_auth(form(
                    InlineAuthMode::SignIn,
                    Some(InlineAuthProblem::WrongPassword),
                    None,
                )),
                PasswordLogin::Unavailable => render_inline_auth(form(
                    InlineAuthMode::SignIn,
                    Some(InlineAuthProblem::Unavailable),
                    None,
                )),
            }
        }
        InlineAuthMode::SignUp => {
            if submission.password.chars().count() < MINIMUM_PASSWORD_LENGTH {
                return render_inline_auth(form(
                    InlineAuthMode::SignUp,
                    Some(InlineAuthProblem::PasswordTooShort),
                    None,
                ));
            }

            let fields = PasswordSignup {
                handle: String::new(),
                email: submission.email.clone(),
                password: submission.password,
                newsletter: submission.newsletter.unwrap_or(false),
                zipcode: String::new(),
            };

            let token = submission.cf_turnstile_response.as_deref().unwrap_or("");

            match sign_up_with_password(session, client_ip, fields, token, Some(page_path.clone()))
                .await
            {
                SignupOutcome::SignedIn(_) => Ok(signed_in_response()),
                SignupOutcome::Deferred => render_inline_auth(form(
                    InlineAuthMode::SignUp,
                    None,
                    Some(submission.email.clone()),
                )),
                SignupOutcome::AlreadyRegistered => render_inline_auth(form(
                    InlineAuthMode::SignIn,
                    Some(InlineAuthProblem::EmailTaken),
                    None,
                )),
                SignupOutcome::RateLimited => render_inline_auth(form(
                    InlineAuthMode::SignUp,
                    Some(InlineAuthProblem::RateLimited),
                    None,
                )),
                SignupOutcome::Unavailable => render_inline_auth(form(
                    InlineAuthMode::SignUp,
                    Some(InlineAuthProblem::Unavailable),
                    None,
                )),
            }
        }
    }
}

/// Staff-only edit log (lazy loaded via HTMX)
#[handler]
pub async fn edit_log(
    Path(id): Path<String>,
    Authenticated(user_info): Authenticated,
) -> poem::Result<poem::Response> {
    use common::message::log::{EditLogRequest, EditLogResponse};

    let user = user_info.ok_or_else(|| {
        poem::Error::from_string(
            "Authentication required",
            poem::http::StatusCode::UNAUTHORIZED,
        )
    })?;

    if !user.is_staff && !user.is_superuser {
        return Err(poem::Error::from_string(
            "Forbidden",
            poem::http::StatusCode::FORBIDDEN,
        ));
    }

    const LOG_LIMIT: i64 = 5;

    let resp: EditLogResponse = request(
        "log.edit_log",
        EditLogRequest {
            target_id: id.clone(),
            limit: LOG_LIMIT,
        },
    )
    .await
    .map_err(|e| {
        poem::Error::from_string(e.to_string(), poem::http::StatusCode::INTERNAL_SERVER_ERROR)
    })?;

    let edit_count = resp.entries.len() as i64;

    // Resolve user IDs to display names
    let user_ids: Vec<Ulid> = resp
        .entries
        .iter()
        .filter_map(|e| Ulid::from_string(&e.user_id).ok())
        .collect();

    let user_map = if !user_ids.is_empty() {
        let user_resp: UserDisplayInfoBatchResponse = request(
            "user.info.display_info_batch",
            UserDisplayInfoBatchRequest { user_ids },
        )
        .await
        .map_err(|e| {
            poem::Error::from_string(e.to_string(), poem::http::StatusCode::INTERNAL_SERVER_ERROR)
        })?;

        user_resp
            .users
            .into_iter()
            .map(|u| (u.user_id.to_string(), u.handle))
            .collect::<HashMap<_, _>>()
    } else {
        HashMap::new()
    };

    let mut entries: Vec<EditLogEntryDisplay> = resp
        .entries
        .into_iter()
        .map(|e| {
            let user_handle = user_map
                .get(&e.user_id)
                .cloned()
                .unwrap_or_else(|| e.user_id.clone());
            EditLogEntryDisplay {
                when: TimeString::try_from(e.when).ok(),
                user_handle,
                field: e.field,
                is_creation: false,
            }
        })
        .collect();

    // If the log has fewer entries than the limit, append the creation date
    if edit_count < LOG_LIMIT {
        let row = sqlx::query!(
            r#"SELECT COALESCE(
                (SELECT created FROM projects WHERE project_id = ?),
                (SELECT created FROM events WHERE event_id = ?)
            ) as "created: String",
            COALESCE(
                (SELECT page_creator_id FROM projects WHERE project_id = ?),
                (SELECT page_creator_id FROM events WHERE event_id = ?)
            ) as "creator_id: String""#,
            id,
            id,
            id,
            id
        )
        .fetch_optional(db())
        .await
        .map_err(|e| {
            poem::Error::from_string(e.to_string(), poem::http::StatusCode::INTERNAL_SERVER_ERROR)
        })?;

        if let Some(row) = row {
            if let Some(created_str) = row.created {
                let when_display = TimeString::try_from(created_str).ok();

                // Look up creator name if we have a creator ID
                let creator_handle = if let Some(ref creator_id) = row.creator_id {
                    if let Ok(creator_ulid) = Ulid::from_string(creator_id) {
                        let resp: Result<UserDisplayInfoBatchResponse, _> = request(
                            "user.info.display_info_batch",
                            UserDisplayInfoBatchRequest {
                                user_ids: vec![creator_ulid],
                            },
                        )
                        .await;
                        resp.ok()
                            .and_then(|r| r.users.into_iter().next())
                            .map(|u| u.handle)
                            .unwrap_or_default()
                    } else {
                        String::new()
                    }
                } else {
                    String::new()
                };

                entries.push(EditLogEntryDisplay {
                    when: when_display,
                    user_handle: creator_handle,
                    field: "Created".to_string(),
                    is_creation: true,
                });
            }
        }
    }

    #[derive(TemplateOnce)]
    #[template(path = "pages/detail_page_edit_log.stpl.html")]
    struct EditLog {
        entries: Vec<EditLogEntryDisplay>,
    }

    let html = EditLog { entries }.render_once().map_err(|e| {
        poem::Error::from_string(e.to_string(), poem::http::StatusCode::INTERNAL_SERVER_ERROR)
    })?;

    Ok(Html(html).into_response())
}

struct EditLogEntryDisplay {
    when: Option<TimeString>,
    user_handle: String,
    field: String,
    is_creation: bool,
}

#[cfg(test)]
mod tests {
    use assert2::check;

    use super::*;

    #[test]
    fn an_unlisted_page_says_whether_it_was_ever_listed() {
        check!(PublishStatus::of(true, false).label() == "Published");
        check!(PublishStatus::of(true, true).is_published());
        check!(PublishStatus::of(false, false).label() == "Not yet published");
        check!(PublishStatus::of(false, true).label() == "Not published");
    }

    fn platform_form() -> PlatformAccountForm {
        PlatformAccountForm {
            target_id: Ulid::new().to_string(),
            platform: LinkedPlatform::Zooniverse,
            project_name: "Artifact InSPECtor".to_string(),
            visitor: PlatformAccountVisitor::SignedIn {
                saved: String::new(),
            },
            changing: false,
            outcome: PlatformAccountOutcome::Unsubmitted,
        }
    }

    fn signed_out() -> PlatformAccountVisitor {
        PlatformAccountVisitor::SignedOut {
            return_to: "/projects/artifact-inspector?ref=news".to_string(),
        }
    }

    fn signed_in(saved: &str) -> PlatformAccountVisitor {
        PlatformAccountVisitor::SignedIn {
            saved: saved.to_string(),
        }
    }

    fn inline_auth_form() -> InlineAuthForm {
        InlineAuthForm {
            target_id: Ulid::new().to_string(),
            page_path: crate::project::detail::path("backyard-worlds"),
            mode: InlineAuthMode::SignUp,
            email: String::new(),
            offer_newsletter: true,
            problem: None,
            pending_email: None,
        }
    }

    fn inaturalist_form(visitor: PlatformAccountVisitor) -> PlatformAccountForm {
        PlatformAccountForm {
            platform: LinkedPlatform::INaturalist,
            project_name: "City Nature Challenge".to_string(),
            visitor,
            ..platform_form()
        }
    }

    #[test]
    fn a_signed_out_visitor_is_sent_to_sign_in_and_back() {
        let html = PlatformAccountForm {
            visitor: signed_out(),
            ..platform_form()
        }
        .render_once()
        .unwrap();

        check!(html.contains("Connect Your Zooniverse Account</h3>"));
        check!(html.contains("Artifact InSPECtor is hosted on Zooniverse.<br>Connect once"));
        check!(html.contains(
            r#"href="/login?next=%2Fprojects%2Fartifact-inspector%3Fref%3Dnews">Log in or sign up on SciStarter</a>"#
        ));
        check!(html.contains("Log in or sign up on Zooniverse<span"));
        check!(html.contains("<li>Enter your Zooniverse username</li>"));
        check!(html.contains(
            "This is a one-time setup, even if you join more SciStarter Affiliate Zooniverse projects in the future!"
        ));
        check!(!html.contains("<input"));
        check!(!html.contains("inline-auth"));
        check!(!html.contains("(done)"));
    }

    #[test]
    fn a_signed_in_visitor_without_a_username_names_one() {
        let html = inaturalist_form(signed_in("")).render_once().unwrap();

        check!(html.contains("Logged in to SciStarter<span class=\"sr-only\"> (done)</span>"));
        check!(html.contains("Log in or sign up on iNaturalist<span"));
        check!(html.contains(r#"placeholder="Enter your iNaturalist username""#));
        check!(html.contains("Connect My Account"));
        check!(!html.contains("disabled"));
        check!(html.contains(">Only observations uploaded after connecting can be credited."));
        // Every iNaturalist project credits, not only the affiliates.
        check!(html.contains(
            "This is a one-time setup, even if you join more iNaturalist projects in the future!"
        ));
        check!(!html.contains("/login?next="));
        check!(!html.contains("Keep "));
        // Only Zooniverse's username is easily mistaken.
        check!(!html.contains("the name after the @"));
    }

    #[test]
    fn the_platforms_own_page_does_not_say_it_is_hosted_on_itself() {
        let html = PlatformAccountForm {
            project_name: "Zooniverse ".to_string(),
            ..platform_form()
        }
        .render_once()
        .unwrap();

        check!(html.contains(
            "<p>Connect once to credit contributions to this project on your SciStarter Dashboard.</p>"
        ));
        check!(!html.contains("hosted on"));
    }

    #[test]
    fn zooniverse_says_where_to_find_the_username() {
        let html = platform_form().render_once().unwrap();

        check!(html.contains("the name after the @ under your name on the Zooniverse home page."));
        check!(html.contains("Only classifications made after connecting can be credited."));
    }

    #[test]
    fn a_connected_visitor_is_told_so() {
        let html = PlatformAccountForm {
            outcome: PlatformAccountOutcome::Saved,
            ..inaturalist_form(signed_in("Stargazer"))
        }
        .render_once()
        .unwrap();

        check!(html.contains(
            r#"<p class="project__connected" tabindex="-1" autofocus>&#10003; You&rsquo;re connected and ready!</p>"#
        ));
        check!(html.contains("iNaturalist account: <strong>Stargazer</strong>"));
        check!(html.contains("?change=true"));
        check!(html.contains("New observations appear on your"));
        // The panel's button starts them on the project, not this.
        check!(!html.contains("Start City Nature Challenge"));
        check!(!html.contains("Connect Your"));
        check!(!html.contains("<input"));
    }

    #[test]
    fn a_visitor_already_connected_keeps_focus_where_the_page_puts_it() {
        let html = PlatformAccountForm {
            outcome: PlatformAccountOutcome::Unsubmitted,
            ..inaturalist_form(signed_in("Stargazer"))
        }
        .render_once()
        .unwrap();

        check!(html.contains("You&rsquo;re connected and ready!"));
        check!(!html.contains("autofocus"));
        check!(!html.contains("tabindex"));
    }

    #[test]
    fn changing_the_username_offers_to_keep_it() {
        let html = PlatformAccountForm {
            changing: true,
            ..inaturalist_form(signed_in("Stargazer"))
        }
        .render_once()
        .unwrap();

        check!(html.contains("Connect Your iNaturalist Account"));
        check!(html.contains(r#"value="""#));
        check!(!html.contains("disabled"));
        check!(html.contains(">Keep Stargazer</button>"));
        check!(!html.contains("one-time setup"), "not while changing it");
    }

    #[test]
    fn clearing_the_username_asks_for_one() {
        let html = PlatformAccountForm {
            outcome: PlatformAccountOutcome::Blank,
            ..inaturalist_form(signed_in(""))
        }
        .render_once()
        .unwrap();

        check!(html.contains("Connect Your iNaturalist Account"));
        check!(html.contains("Please enter your iNaturalist username</p>"));
    }

    #[test]
    fn clearing_a_connected_username_asks_for_one_and_offers_to_keep_it() {
        let html = PlatformAccountForm {
            outcome: PlatformAccountOutcome::Blank,
            ..inaturalist_form(signed_in("Stargazer"))
        }
        .render_once()
        .unwrap();

        check!(html.contains(
            r#"<p class="project__problem" role="alert">Please enter your iNaturalist username</p>"#
        ));
        check!(html.contains(r#"value="""#));
        check!(!html.contains("disabled"));
        check!(html.contains(">Keep Stargazer</button>"));
    }

    #[test]
    fn only_the_connected_username_trimmed_is_already_connected() {
        let form = inaturalist_form(signed_in("Stargazer"));

        check!(form.already_connected("  Stargazer ") == Some("Stargazer"));
        check!(form.already_connected("stargazer") == None);
        check!(form.already_connected("Moonwatcher") == None);
        check!(form.already_connected("   ") == None);
        check!(inaturalist_form(signed_in("")).already_connected("") == None);
        check!(inaturalist_form(signed_out()).already_connected("Stargazer") == None);
    }

    #[test]
    fn the_username_already_connected_is_said_to_be() {
        let html = PlatformAccountForm {
            outcome: PlatformAccountOutcome::AlreadyConnected("Stargazer".to_string()),
            ..inaturalist_form(signed_in("Stargazer"))
        }
        .render_once()
        .unwrap();

        check!(html.contains(
            r#"<p class="project__problem" role="alert">Stargazer is already connected</p>"#
        ));
        check!(html.contains(r#"value="Stargazer""#));
        check!(!html.contains("disabled"));
        check!(!html.contains("connected and ready"));
        check!(html.contains(">Keep Stargazer</button>"));
    }

    #[test]
    fn a_login_zooniverse_does_not_have_is_refused_and_the_old_one_kept() {
        let html = PlatformAccountForm {
            outcome: PlatformAccountOutcome::Unknown("Star Gazer".to_string()),
            ..PlatformAccountForm {
                visitor: signed_in("stargazer"),
                ..platform_form()
            }
        }
        .render_once()
        .unwrap();

        check!(html.contains("Connect Your Zooniverse Account"));
        check!(!html.contains("connected and ready"));
        check!(html.contains(
            "Zooniverse username not recognized: Star Gazer. Your username is the name after the @ under your name on the Zooniverse home page."
        ));
        check!(html.contains(r#"value="Star Gazer""#));
        check!(html.contains(">Keep stargazer</button>"));
    }

    #[test]
    fn the_inline_form_switches_between_signing_up_and_in() {
        let sign_up = inline_auth_form().render_once().unwrap();
        assert!(sign_up.contains(r#"name="mode" value="sign_up""#));
        assert!(sign_up.contains(r#"name="newsletter""#));
        assert!(sign_up.contains("?mode=sign_in"));

        let sign_in = InlineAuthForm {
            mode: InlineAuthMode::SignIn,
            email: "stargazer@example.invalid".to_string(),
            problem: Some(InlineAuthProblem::WrongPassword),
            ..inline_auth_form()
        }
        .render_once()
        .unwrap();
        assert!(sign_in.contains(r#"name="mode" value="sign_in""#));
        assert!(sign_in.contains(r#"value="stargazer@example.invalid""#));
        assert!(sign_in.contains("Incorrect email or password."));
        assert!(!sign_in.contains("<turnstile-widget"));
    }

    #[test]
    fn a_deferred_signup_says_to_check_email() {
        let html = InlineAuthForm {
            pending_email: Some("stargazer@example.invalid".to_string()),
            ..inline_auth_form()
        }
        .render_once()
        .unwrap();

        assert!(html.contains("Check your email."));
        assert!(!html.contains("<form"));
    }
}
