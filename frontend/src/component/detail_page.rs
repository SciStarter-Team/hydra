use std::sync::Arc;
use std::time::Duration;

use anyhow::Error;
use common::{
    linked_platform::LinkedPlatform,
    message::{
        dashboard::{UserProfile, UserProfileUpdate},
        log::{
            LastChangedRequest, LastChangedResponse, ProjectLikesRequest, ProjectLikesResponse,
            ProjectMemberCountRequest, ProjectMemberCountResponse, ProjectReviewsRequest,
            ProjectReviewsResponse, RatingSetRequest, ReviewEntry, ReviewSetRequest, SharePlatform,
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
use crate::event::EventStatus;
use crate::lazy_cache::{LazyCached, get_cached};
use crate::local_time::{TimeFormat, local_time};
use crate::middleware::analytics::{Device, Interaction};
use crate::middleware::authorization::Authenticated;
use crate::peering::LoadStorePeered;
use crate::project::ProjectStatus;
use crate::project::linked_platform::{NamedAccount, name_account};

pub mod event;
pub mod project;

const DOMAIN: &str = env!("DOMAIN");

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

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DetailPageStatus {
    Active,
    Finished,
    Hiatus,
    Pending,
    Hidden,
    Cancelled,
}

impl DetailPageStatus {
    pub fn is_active(&self) -> bool {
        matches!(self, Self::Active)
    }

    pub fn alert_message(&self) -> &'static str {
        match self {
            Self::Active => "",
            Self::Finished => "This project is complete.",
            Self::Hiatus => "This project is on hiatus.",
            Self::Pending => "This project is pending review.",
            Self::Hidden => "This project is not currently visible.",
            Self::Cancelled => "This event has been cancelled.",
        }
    }

    /// The status as staff are shown it.
    pub fn label(&self) -> &'static str {
        match self {
            Self::Active => "Active",
            Self::Finished => "Complete",
            Self::Hiatus => "On hiatus",
            Self::Pending => "Pending review",
            Self::Hidden => "Hidden",
            Self::Cancelled => "Cancelled",
        }
    }
}

impl From<ProjectStatus> for DetailPageStatus {
    fn from(s: ProjectStatus) -> Self {
        match s {
            ProjectStatus::Active | ProjectStatus::PeriodicallyActive => Self::Active,
            ProjectStatus::Complete | ProjectStatus::Expired => Self::Finished,
            ProjectStatus::Hiatus => Self::Hiatus,
            ProjectStatus::Pending => Self::Pending,
            ProjectStatus::Hidden => Self::Hidden,
        }
    }
}

impl From<EventStatus> for DetailPageStatus {
    fn from(s: EventStatus) -> Self {
        match s {
            EventStatus::Active => Self::Active,
            EventStatus::Cancelled => Self::Cancelled,
            EventStatus::Expired => Self::Finished,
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
    pub user_handle: String,
    pub user_image: String,
    pub text: String,
    pub when: TimeString,
}

// ---------------------------------------------------------------------------
// Lazy-cached participant count
// ---------------------------------------------------------------------------

#[derive(Clone)]
struct ParticipantCount {
    project_id: Ulid,
}

impl LazyCached for ParticipantCount {
    fn cache_key(&self) -> String {
        format!("participant_count:{}", self.project_id)
    }

    fn max_age(&self) -> Duration {
        Duration::from_secs(3600)
    }

    async fn fetch_fresh(&self) -> Result<String, Error> {
        let resp: ProjectMemberCountResponse = request(
            "log.project_member_count",
            ProjectMemberCountRequest {
                project_id: self.project_id.to_string(),
            },
        )
        .await?;
        Ok(resp.count.to_string())
    }
}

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
pub(crate) async fn cached_project_reviews(
    target_id: Ulid,
) -> Result<ProjectReviewsResponse, Error> {
    let json = get_cached(&ReviewsCache { target_id }).await?;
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

/// A page's editable fields, each rendered through the display partial an
/// inline save renders it with, so that a saved field always matches the
/// field on a full page render.
pub struct EditableFields {
    target_id: String,
    kind: DetailPageKind,
    can_edit: bool,
    rendered: HashMap<String, super::detail_page_edit::FieldDisplay>,
}

impl EditableFields {
    /// The fields of the page `target_id`, from their saved `values`.
    pub async fn render(
        target_id: &str,
        kind: DetailPageKind,
        can_edit: bool,
        values: &HashMap<&'static str, String>,
    ) -> Self {
        EditableFields {
            target_id: target_id.to_string(),
            kind,
            can_edit,
            rendered: super::detail_page_edit::render_fields(target_id, kind, can_edit, values)
                .await,
        }
    }

    /// The display partial for an editable field, for inclusion via `<%+ %>`.
    pub fn get(&self, field_type: &str) -> super::detail_page_edit::FieldDisplay {
        self.rendered.get(field_type).cloned().unwrap_or_else(|| {
            super::detail_page_edit::FieldDisplay::build(
                self.target_id.clone(),
                field_type,
                self.kind,
                String::new(),
                self.can_edit,
                String::new(),
                true,
            )
        })
    }
}

/// What the "How to Get Started" box says ahead of the project's own
/// instructions, in the order the cases are tried.
#[derive(Clone)]
pub enum GetStartedGuidance {
    /// The project's own replacement for everything below, in the variant for
    /// a signed-in or a signed-out visitor. Staff-written HTML.
    Custom(String),
    /// Connect an account on the platform that credits this project.
    LinkedPlatform(PlatformAccountForm),
    /// An affiliate that credits participation recorded under the
    /// participant's SciStarter email address.
    Affiliate,
    Nothing,
}

impl GetStartedGuidance {
    /// The guidance for a project page, by the precedence orrery's project
    /// page gives it.
    fn for_project(
        signed_in: bool,
        prefix_logged_in: String,
        prefix_logged_out: String,
        is_affiliate: bool,
        platform_account: Option<PlatformAccountForm>,
    ) -> Self {
        let custom = if signed_in {
            prefix_logged_in
        } else {
            prefix_logged_out
        };

        if !custom.is_empty() {
            GetStartedGuidance::Custom(custom)
        } else if let Some(form) = platform_account {
            GetStartedGuidance::LinkedPlatform(form)
        } else if is_affiliate {
            GetStartedGuidance::Affiliate
        } else {
            GetStartedGuidance::Nothing
        }
    }

    pub fn is_nothing(&self) -> bool {
        matches!(self, GetStartedGuidance::Nothing)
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
    /// The project's own site, which a connected visitor is sent on to.
    pub project_url: String,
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
                PlatformAccountOutcome::Unknown(typed) => typed,
                _ => saved,
            },
            keep: (!saved.is_empty()).then_some(saved),
        }
    }

    /// Whether submitting `value` would change nothing, so the button that
    /// submits it is disabled. The template's script applies the same rule
    /// as the visitor types.
    pub fn submits_nothing(value: &str, keep: Option<&str>) -> bool {
        let value = value.trim();

        value.is_empty() || Some(value) == keep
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
    Saved,
    Blank,
    /// The platform has no account with the username given.
    Unknown(String),
}

impl PlatformAccountOutcome {
    /// Whether the username given was refused, leaving the visitor to try
    /// again.
    pub fn refused(&self) -> bool {
        matches!(
            self,
            PlatformAccountOutcome::Blank | PlatformAccountOutcome::Unknown(_)
        )
    }
}

/// The path a project's page is served at.
pub fn project_page_path(slug: &str) -> String {
    format!("{}{slug}", crate::entity::EntityKind::Project.path_prefix())
}

// ---------------------------------------------------------------------------
// Include structs for template partials
// ---------------------------------------------------------------------------

#[derive(TemplateOnce)]
#[template(path = "pages/detail_page_like_button.stpl.html")]
pub struct LikeButtonInclude<'a> {
    pub like_count: i64,
    pub user_has_liked: bool,
    pub target_id: &'a str,
}

/// The link that sends a visitor on to a project's own site. Every button
/// that does so is this link, so that they all take the same path there.
#[derive(TemplateOnce)]
#[template(path = "pages/detail_page_visit_link.stpl.html")]
pub struct VisitLinkInclude<'a> {
    pub url: &'a str,
    pub label: &'a str,
    /// Classes beyond the button's own.
    pub class: &'a str,
}

#[derive(TemplateOnce)]
#[template(path = "pages/detail_page_save_button.stpl.html")]
pub struct SaveButtonInclude<'a> {
    pub saved: bool,
    pub target_id: &'a str,
}

#[derive(TemplateOnce)]
#[template(path = "pages/detail_page_review_form.stpl.html")]
pub struct ReviewFormInclude<'a> {
    pub target_id: &'a str,
}

#[derive(TemplateOnce)]
#[template(path = "pages/detail_page_review.stpl.html")]
pub struct ReviewEntryInclude<'a> {
    pub review: &'a ReviewForDisplay,
    pub oob: bool,
}

/// Switches an editor's view of a page between editing and previewing it.
#[derive(TemplateOnce)]
#[template(path = "pages/detail_page_edit_toggle.stpl.html")]
pub struct EditModeToggle;

/// What staff are told of a page's standing, and what everyone is told when
/// it isn't active.
#[derive(TemplateOnce)]
#[template(path = "pages/detail_page_status.stpl.html")]
pub struct PageStatus<'a> {
    pub staff_editor: bool,
    pub status: &'a DetailPageStatus,
    /// Whether staff are told the page's status as well as whether it's
    /// published.
    pub names_status: bool,
    pub publish_status: PublishStatus,
}

/// A page's image and its credit.
#[derive(TemplateOnce)]
#[template(path = "pages/detail_page_image.stpl.html")]
pub struct DetailImage<'a> {
    pub target_id: &'a str,
    pub image: &'a str,
    pub image_credit: &'a str,
    /// The page's name, which describes the image.
    pub name: &'a str,
    pub can_edit: bool,
}

/// What a visitor can do with a page, beside its name.
#[derive(TemplateOnce)]
#[template(path = "pages/detail_page_actions.stpl.html")]
pub struct DetailActions<'a> {
    pub target_id: &'a str,
    /// The page's own site, which the visit button goes to; none when empty.
    pub url: &'a str,
    /// Whether the visitor saved the page, for a page that can be saved.
    pub saved: Option<bool>,
    pub signed_in: bool,
    pub can_edit: bool,
    /// Whether the visitor joined, for a page that can be joined.
    pub joined: Option<bool>,
}

/// How to take part, under the page's description.
#[derive(TemplateOnce)]
#[template(path = "pages/detail_page_how_to_join.stpl.html")]
pub struct HowToJoinBox<'a> {
    pub heading: &'a str,
    /// What the page says ahead of the organizer's instructions, for a page
    /// that gives guidance.
    pub guidance: Option<&'a GetStartedGuidance>,
    /// The organizer's instructions, as HTML.
    pub how_to_join: &'a str,
    /// Their editable field.
    pub field: super::detail_page_edit::FieldDisplay,
    pub can_edit: bool,
}

// ---------------------------------------------------------------------------
// Page wrapper (outermost template)
// ---------------------------------------------------------------------------

#[derive(TemplateOnce)]
#[template(path = "pages/detail_page.stpl.html")]
pub struct DetailPageWrapper<C: TemplateOnce> {
    pub head: <crate::component::Head as Component>::Prepared,
    pub layout: crate::component::layout::StandardLayoutPrepared<C>,
    pub title: String,
    /// Open Graph metadata so social shares use the entity's own uploaded image
    /// and details, rather than scraping the SciStarter logo from the header.
    pub og_title: String,
    pub og_description: String,
    /// Absolute URL of the entity's uploaded image. Empty when none was uploaded.
    pub og_image: String,
    pub og_url: String,
}

/// What a page tells the sites it's shared on about itself.
pub struct OpenGraph {
    pub title: String,
    pub description: String,
    /// Absolute URL of the page's uploaded image; empty when none was.
    pub image: String,
}

/// A whole project or event page at `path`: `content` in the site's layout,
/// under `head` and the tags a share is drawn from.
async fn page_response<C: TemplateOnce>(
    content: C,
    head: crate::component::Head,
    open_graph: OpenGraph,
    path: String,
    user_info: Option<Arc<BasicInfo>>,
) -> Result<poem::Response, Error> {
    let og_url = format!("https://{}{}", DOMAIN, path);
    let layout = crate::component::StandardLayout::new(path, content)
        .prepare(user_info)
        .await?;

    DetailPageWrapper {
        head: head.prepare(None).await?,
        layout,
        title: open_graph.title.clone(),
        og_title: open_graph.title,
        og_description: open_graph.description,
        og_image: open_graph.image,
        og_url,
    }
    .into_response(None)
    .await
}

// ---------------------------------------------------------------------------
// What both pages load
// ---------------------------------------------------------------------------

/// The like count of the page `target`, which is cached on each frontend,
/// and whether `user` likes it, which is asked live.
async fn likes(target: Ulid, user: Option<&BasicInfo>) -> Result<(i64, bool), Error> {
    let count = cached_like_count(target).await?;
    let liked = match user {
        Some(user) => user_has_liked(target, user.user_id).await?,
        None => false,
    };
    Ok((count, liked))
}

/// The tags of a page that the viewer is shown: staff's own tags are shown
/// to staff alone.
fn shown_tags(tags: Vec<String>, is_staff_editor: bool) -> Vec<String> {
    tags.into_iter()
        .filter(|tag| crate::tag::shown_to(tag, is_staff_editor))
        .collect()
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
async fn contacts(kind: DetailPageKind, id: &str) -> Result<Vec<ContactDisplay>, Error> {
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

/// The non-staff managers of the page `id`, by email, for its editors.
async fn managers(kind: DetailPageKind, id: &str) -> Result<Vec<ManagerDisplay>, Error> {
    let user_ids =
        match kind {
            DetailPageKind::Project => sqlx::query_scalar!(
                r#"SELECT user_id FROM project_page_editors WHERE project_id = ? ORDER BY user_id"#,
                id
            )
            .fetch_all(db())
            .await?,
            DetailPageKind::Event => {
                sqlx::query_scalar!(
                    r#"SELECT user_id FROM event_page_editors WHERE event_id = ? ORDER BY user_id"#,
                    id
                )
                .fetch_all(db())
                .await?
            }
        };
    let user_ids: Vec<Ulid> = user_ids
        .into_iter()
        .filter_map(|s| s.parse::<Ulid>().ok())
        .collect();

    let resolved: HashMap<Ulid, String> =
        crate::admin::autocomplete::resolve_user_names(user_ids.clone())
            .await
            .unwrap_or_default()
            .into_iter()
            .collect();

    Ok(user_ids
        .into_iter()
        .map(|uid| ManagerDisplay {
            user_id: uid.to_string(),
            email: resolved
                .get(&uid)
                .cloned()
                .unwrap_or_else(|| uid.to_string()),
        })
        .collect())
}

// ---------------------------------------------------------------------------
// Review enrichment helper
// ---------------------------------------------------------------------------

/// Attach author display identity to reviews, dropping those written by a
/// private user. Naming the author as "Private" would not be enough: a
/// review is free text that routinely identifies whoever wrote it, so the
/// whole entry stays out of the public list — the same rule orrery's
/// review query applies.
pub(crate) async fn enrich_reviews(
    reviews: Vec<ReviewEntry>,
) -> Result<Vec<ReviewForDisplay>, Error> {
    let user_ids: Vec<Ulid> = reviews
        .iter()
        .filter_map(|r| Ulid::from_string(&r.user_id).ok())
        .collect();

    let user_info_map = if !user_ids.is_empty() {
        let response: UserDisplayInfoBatchResponse = request(
            "user.info.display_info_batch",
            UserDisplayInfoBatchRequest { user_ids },
        )
        .await?;

        response
            .users
            .into_iter()
            .map(|u| (u.user_id.to_string(), u))
            .collect::<HashMap<_, _>>()
    } else {
        HashMap::new()
    };

    Ok(reviews
        .into_iter()
        .filter_map(|review| {
            let (user_handle, user_image) = match user_info_map.get(&review.user_id) {
                Some(info) if info.private => return None,
                Some(info) => (info.handle.clone(), info.image.clone()),
                // An author the user service doesn't know (a deleted
                // account, or an id that never was one).
                None => (format!("({})", review.user_id), String::new()),
            };

            Some(ReviewForDisplay {
                user_id: review.user_id,
                user_handle,
                user_image,
                text: review.text,
                when: TimeString::try_from(review.when).unwrap_or_else(|_| TimeString::now()),
            })
        })
        .collect())
}

// ---------------------------------------------------------------------------
// HTMX endpoint handlers
// ---------------------------------------------------------------------------

/// Toggle like on a project/event
#[handler]
pub async fn toggle_like(
    Path(id): Path<String>,
    Authenticated(user_info): Authenticated,
) -> poem::Result<poem::Response> {
    let user = user_info.ok_or_else(|| {
        poem::Error::from_string(
            "Authentication required",
            poem::http::StatusCode::UNAUTHORIZED,
        )
    })?;
    let user_id = user.user_id.to_string();

    // Determine the current like state, then flip it. The log-service is the
    // single source of truth for likes (orrery-synced history + new hydra likes).
    let current: ProjectLikesResponse = request(
        "log.project_likes",
        ProjectLikesRequest {
            project_id: id.clone(),
            user_id: Some(user_id.clone()),
        },
    )
    .await
    .map_err(|e| {
        poem::Error::from_string(e.to_string(), poem::http::StatusCode::INTERNAL_SERVER_ERROR)
    })?;

    let updated: ProjectLikesResponse = request(
        "log.rating_set",
        RatingSetRequest {
            project_id: id.clone(),
            user_id,
            liked: !current.liked,
        },
    )
    .await
    .map_err(|e| {
        poem::Error::from_string(e.to_string(), poem::http::StatusCode::INTERNAL_SERVER_ERROR)
    })?;

    #[derive(TemplateOnce)]
    #[template(path = "pages/detail_page_like_button.stpl.html")]
    struct LikeButton {
        like_count: i64,
        user_has_liked: bool,
        target_id: String,
    }

    let html = LikeButton {
        like_count: updated.count,
        user_has_liked: updated.liked,
        target_id: id,
    }
    .render_once()
    .map_err(|e| {
        poem::Error::from_string(e.to_string(), poem::http::StatusCode::INTERNAL_SERVER_ERROR)
    })?;

    Ok(Html(html).into_response())
}

/// Save a project for later.
#[handler]
pub async fn save_project(
    Path(id): Path<String>,
    Authenticated(user_info): Authenticated,
) -> poem::Result<poem::Response> {
    let user = signed_in(user_info)?;

    let _response: BookmarkCreateResponse = request(
        "user.bookmarks.create",
        BookmarkCreateRequest {
            user_id: user.user_id,
            project_id: id.clone(),
        },
    )
    .await
    .map_err(internal_error)?;

    save_button(true, &id)
}

/// Withdraw a save.
#[handler]
pub async fn unsave_project(
    Path(id): Path<String>,
    Authenticated(user_info): Authenticated,
) -> poem::Result<poem::Response> {
    let user = signed_in(user_info)?;

    let _removed: bool = request(
        "user.bookmarks.delete",
        BookmarkDeleteRequest {
            user_id: user.user_id,
            project_id: id.clone(),
        },
    )
    .await
    .map_err(internal_error)?;

    save_button(false, &id)
}

fn signed_in(user_info: Option<Arc<BasicInfo>>) -> poem::Result<Arc<BasicInfo>> {
    user_info.ok_or_else(|| {
        poem::Error::from_string(
            "Authentication required",
            poem::http::StatusCode::UNAUTHORIZED,
        )
    })
}

/// The save button, showing whether the project is `saved`.
fn save_button(saved: bool, target_id: &str) -> poem::Result<poem::Response> {
    let html = SaveButtonInclude { saved, target_id }
        .render_once()
        .map_err(|e| internal_error(e.into()))?;

    Ok(Html(html).into_response())
}

/// Share modal
#[handler]
pub async fn share_modal(Path(id): Path<String>) -> poem::Result<poem::Response> {
    let id_str = id.clone();

    // Look up the project/event name, slug, kind, and uploaded image
    let row = sqlx::query!(
        r#"
        SELECT
            e.slug,
            e.kind,
            COALESCE(p.name, ev.name) as "name!: String",
            COALESCE(p.image, ev.image) as "image!: String"
        FROM entities e
        LEFT JOIN projects p ON e.target = p.project_id AND e.kind = 'Project'
        LEFT JOIN events ev ON e.target = ev.event_id AND e.kind = 'Event'
        WHERE e.target = ?
        "#,
        id_str
    )
    .fetch_optional(db())
    .await
    .map_err(|e| {
        poem::Error::from_string(e.to_string(), poem::http::StatusCode::INTERNAL_SERVER_ERROR)
    })?
    .ok_or_else(|| poem::Error::from_string("Not found", poem::http::StatusCode::NOT_FOUND))?;

    // Build the canonical, absolute page URL for sharing.
    let path_prefix = match row.kind.as_str() {
        "Event" => "/events/",
        _ => "/projects/",
    };
    let share_url = format!("https://{}{}{}", DOMAIN, path_prefix, row.slug);

    #[derive(TemplateOnce)]
    #[template(path = "pages/detail_page_share_modal.stpl.html")]
    struct ShareModal {
        /// Entity ULID, used by share controls to report clicks for analytics.
        target_id: String,
        name: String,
        share_url: String,
        /// Absolute URL of the uploaded image, shared to Instagram. Empty when none.
        image: String,
    }

    let html = ShareModal {
        target_id: id,
        name: row.name,
        image: row.image,
        share_url,
    }
    .render_once()
    .map_err(|e| {
        poem::Error::from_string(e.to_string(), poem::http::StatusCode::INTERNAL_SERVER_ERROR)
    })?;

    Ok(Html(html).into_response())
}

/// Compose-a-message modal. Lets a logged-in visitor send a message to this
/// project/event; the entity's inbox (a personal forum keyed by the entity
/// ULID) receives it, and its managers read/reply. Mirrors the share modal's
/// fragment+dialog pattern; the form posts to the unified
/// `/dashboard/messages/send`.
#[handler]
pub async fn message_modal(
    Authenticated(user_info): Authenticated,
    Path(id): Path<String>,
) -> poem::Result<poem::Response> {
    use poem::http::StatusCode;

    // Messaging requires a signed-in sender.
    if user_info.is_none() {
        return Err(poem::Error::from_string(
            "Please log in to send a message.",
            StatusCode::UNAUTHORIZED,
        ));
    }

    // Confirm the id is a real project/event and get its name for the title.
    let row = sqlx::query!(
        r#"
        SELECT COALESCE(p.name, ev.name) as "name!: String"
        FROM entities e
        LEFT JOIN projects p ON e.target = p.project_id AND e.kind = 'Project'
        LEFT JOIN events ev ON e.target = ev.event_id AND e.kind = 'Event'
        WHERE e.target = ?
        "#,
        id
    )
    .fetch_optional(db())
    .await
    .map_err(|e| poem::Error::from_string(e.to_string(), StatusCode::INTERNAL_SERVER_ERROR))?
    .ok_or_else(|| poem::Error::from_string("Not found", StatusCode::NOT_FOUND))?;

    #[derive(TemplateOnce)]
    #[template(path = "pages/detail_page_message_modal.stpl.html")]
    struct MessageModal {
        target_id: String,
        name: String,
    }

    let html = MessageModal {
        target_id: id,
        name: row.name,
    }
    .render_once()
    .map_err(|e| poem::Error::from_string(e.to_string(), StatusCode::INTERNAL_SERVER_ERROR))?;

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

/// Map modal
#[handler]
pub async fn map_modal(Path(id): Path<String>) -> poem::Result<poem::Response> {
    // Try projects first, then events
    let point = sqlx::query_scalar!(
        r#"SELECT AsGeoJSON(point) as "point: String" FROM projects WHERE project_id = ?"#,
        id
    )
    .fetch_optional(db())
    .await
    .map_err(|e| {
        poem::Error::from_string(e.to_string(), poem::http::StatusCode::INTERNAL_SERVER_ERROR)
    })?
    .flatten();

    let point = if point.is_none() {
        sqlx::query_scalar!(
            r#"SELECT AsGeoJSON(point) as "point: String" FROM events WHERE event_id = ?"#,
            id
        )
        .fetch_optional(db())
        .await
        .map_err(|e| {
            poem::Error::from_string(e.to_string(), poem::http::StatusCode::INTERNAL_SERVER_ERROR)
        })?
        .flatten()
    } else {
        point
    };

    let geojson = point.unwrap_or_default();

    #[derive(TemplateOnce)]
    #[template(path = "pages/detail_page_map_modal.stpl.html")]
    struct MapModal {
        geojson: String,
    }

    let html = MapModal { geojson }.render_once().map_err(|e| {
        poem::Error::from_string(e.to_string(), poem::http::StatusCode::INTERNAL_SERVER_ERROR)
    })?;

    Ok(Html(html).into_response())
}

/// Submit a review
#[handler]
pub async fn submit_review(
    Path(id): Path<String>,
    Authenticated(user_info): Authenticated,
    poem::web::Form(form): poem::web::Form<ReviewForm>,
) -> poem::Result<poem::Response> {
    let user = user_info.ok_or_else(|| {
        poem::Error::from_string(
            "Authentication required",
            poem::http::StatusCode::UNAUTHORIZED,
        )
    })?;
    // Store the review in the log-service (single source of truth for reviews,
    // unifying orrery-synced history with new hydra reviews).
    let stored: ReviewEntry = request(
        "log.review_set",
        ReviewSetRequest {
            project_id: id.clone(),
            user_id: user.user_id.to_string(),
            text: form.text.clone(),
            private: form.private,
        },
    )
    .await
    .map_err(|e| {
        poem::Error::from_string(e.to_string(), poem::http::StatusCode::INTERNAL_SERVER_ERROR)
    })?;

    // A private review is hidden from the public list, so don't echo a card back.
    if form.private {
        return Ok(Html(String::new()).into_response());
    }

    // Get user display info
    let response: UserDisplayInfoBatchResponse = request(
        "user.info.display_info_batch",
        UserDisplayInfoBatchRequest {
            user_ids: vec![user.user_id],
        },
    )
    .await
    .map_err(|e| {
        poem::Error::from_string(e.to_string(), poem::http::StatusCode::INTERNAL_SERVER_ERROR)
    })?;

    let (handle, image) = response
        .users
        .into_iter()
        .next()
        .map(|u| (u.handle, u.image))
        .unwrap_or_else(|| (format!("({})", user.user_id), String::new()));

    #[derive(TemplateOnce)]
    #[template(path = "pages/detail_page_review.stpl.html")]
    struct ReviewCard {
        review: ReviewForDisplay,
        oob: bool,
    }

    let html = ReviewCard {
        review: ReviewForDisplay {
            user_id: user.user_id.to_string(),
            user_handle: handle,
            user_image: image,
            text: stored.text,
            when: TimeString::try_from(stored.when).unwrap_or_else(|_| TimeString::now()),
        },
        oob: true,
    }
    .render_once()
    .map_err(|e| {
        poem::Error::from_string(e.to_string(), poem::http::StatusCode::INTERNAL_SERVER_ERROR)
    })?;

    Ok(Html(html).into_response())
}

#[derive(serde::Deserialize)]
pub struct ReviewForm {
    pub text: String,
    /// Checkbox; absent when unchecked, so default to public.
    #[serde(default)]
    pub private: bool,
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

/// Add entity to list
#[handler]
pub async fn add_to_list(
    Path(id): Path<String>,
    Authenticated(user_info): Authenticated,
    poem::web::Form(form): poem::web::Form<AddToListForm>,
) -> poem::Result<poem::Response> {
    let _user = user_info.ok_or_else(|| {
        poem::Error::from_string(
            "Authentication required",
            poem::http::StatusCode::UNAUTHORIZED,
        )
    })?;

    // Look up entity slug
    let slug = sqlx::query_scalar!("SELECT slug FROM entities WHERE target = ?", id)
        .fetch_optional(db())
        .await
        .map_err(|e| {
            poem::Error::from_string(e.to_string(), poem::http::StatusCode::INTERNAL_SERVER_ERROR)
        })?
        .ok_or_else(|| {
            poem::Error::from_string("Entity not found", poem::http::StatusCode::NOT_FOUND)
        })?;

    let list_id = Ulid::from_string(&form.list_id).map_err(|e| {
        poem::Error::from_string(e.to_string(), poem::http::StatusCode::BAD_REQUEST)
    })?;

    let entry = crate::entity_list::EntityListEntry {
        entry_id: Ulid::new(),
        list_id,
        priority: 0,
        added_at: TimeString::now().to_string(),
        entity_slug: slug,
        note: String::new(),
        link: String::new(),
        // Adding a project to a list is the act of putting it there; drafting
        // is a curation feature, reached from the list's own editor.
        published: true,
    };
    entry.store().await.map_err(|e| {
        poem::Error::from_string(e.to_string(), poem::http::StatusCode::INTERNAL_SERVER_ERROR)
    })?;

    Ok(Html("<div>Added to list!</div>").into_response())
}

#[derive(serde::Deserialize)]
pub struct AddToListForm {
    pub list_id: String,
}

/// "I already joined": the visitor says they take part in this project.
#[handler]
pub async fn record_join(
    Path(id): Path<String>,
    Authenticated(user_info): Authenticated,
) -> poem::Result<poem::Response> {
    let user = user_info.ok_or_else(|| {
        poem::Error::from_string(
            "Authentication required",
            poem::http::StatusCode::UNAUTHORIZED,
        )
    })?;

    crate::project::join(user.user_id, &id, JoinSource::Explicit)
        .await
        .map_err(internal_error)?;

    Ok(
        Html("<div class=\"text-sm text-green-700\">Added to your dashboard.</div>")
            .into_response(),
    )
}

/// The username `user_id` has saved on `platform`, "" if none.
async fn saved_platform_username(user_id: Ulid, platform: LinkedPlatform) -> Result<String, Error> {
    let profile: UserProfile = request("user.profile.get", user_id.to_string()).await?;

    Ok(profile.platform_username(platform).to_string())
}

/// A signed-in visitor's platform-account box on project `id`, as it stands,
/// for a handler to re-render.
///
/// Which platform is the project's to say, not the request's, so the box can
/// only ever name the username the page asks for.
async fn signed_in_platform_account(
    id: &str,
    user_info: Option<Arc<BasicInfo>>,
) -> poem::Result<(Arc<BasicInfo>, PlatformAccountForm)> {
    let user = user_info.ok_or_else(|| {
        poem::Error::from_string(
            "Authentication required",
            poem::http::StatusCode::UNAUTHORIZED,
        )
    })?;

    let project_id: Ulid = id
        .parse()
        .map_err(|_| poem::Error::from_status(poem::http::StatusCode::NOT_FOUND))?;
    let id_str = project_id.to_string();

    let project = sqlx::query!(
        r#"SELECT name, url, is_affiliate as "is_affiliate: bool",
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
        project_url: project.url,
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
    Query(query): Query<PlatformAccountQuery>,
) -> poem::Result<poem::Response> {
    let (_, form) = signed_in_platform_account(&id, user_info).await?;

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
/// Saving through `user.profile.save` stamps the connection time, the floor
/// for importing that platform's activity. The name is read, and a
/// Zooniverse login looked up, by [`name_account`].
#[handler]
pub async fn connect_platform_account(
    Path(id): Path<String>,
    Authenticated(user_info): Authenticated,
    Form(submission): Form<PlatformAccountSubmission>,
) -> poem::Result<poem::Response> {
    let (user, form) = signed_in_platform_account(&id, user_info).await?;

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

            return render_platform_account(PlatformAccountForm {
                visitor: PlatformAccountVisitor::SignedIn {
                    saved: username.clone(),
                },
                outcome: PlatformAccountOutcome::Saved,
                ..form
            });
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

    Ok((project_id, project_page_path(&slug)))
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

    fn actions(saved: Option<bool>, joined: Option<bool>) -> String {
        DetailActions {
            target_id: "01JN83CEPG945JDYRZAJT1BQRW",
            url: "https://example.org",
            saved,
            signed_in: true,
            can_edit: false,
            joined,
        }
        .render_once()
        .unwrap()
    }

    #[test]
    fn a_page_offers_saving_and_joining_only_when_it_can_be() {
        let event = actions(None, None);
        check!(!event.contains(r#"id="save-button""#));
        check!(!event.contains("I already joined"));

        let project = actions(Some(false), Some(false));
        check!(project.contains(r#"id="save-button""#));
        check!(project.contains("I already joined"));

        check!(!actions(Some(true), Some(true)).contains("I already joined"));
    }

    fn how_to_join(
        guidance: Option<&GetStartedGuidance>,
        how_to_join: &str,
        can_edit: bool,
    ) -> String {
        HowToJoinBox {
            heading: "How to participate",
            guidance,
            how_to_join,
            field: crate::component::detail_page_edit::FieldDisplay::build(
                "01JN83CEPG945JDYRZAJT1BQRW".into(),
                "how_to_join",
                DetailPageKind::Event,
                String::new(),
                can_edit,
                how_to_join.into(),
                how_to_join.is_empty(),
            ),
            can_edit,
        }
        .render_once()
        .unwrap()
    }

    #[test]
    fn nothing_on_how_to_join_is_shown_to_editors_alone() {
        check!(!how_to_join(None, "", false).contains("How to participate"));
        check!(how_to_join(None, "", true).contains("edit-only"));
        check!(!how_to_join(None, "<p>Come</p>", false).contains("edit-only"));
        check!(
            how_to_join(Some(&GetStartedGuidance::Affiliate), "", false)
                .contains("SciStarter Affiliate project")
        );
    }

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
            project_url: "https://www.zooniverse.org/projects/artifact-inspector".to_string(),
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
            page_path: project_page_path("backyard-worlds"),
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

    fn guidance(
        signed_in: bool,
        prefixes: (&str, &str),
        is_affiliate: bool,
        platform: bool,
    ) -> GetStartedGuidance {
        GetStartedGuidance::for_project(
            signed_in,
            prefixes.0.to_string(),
            prefixes.1.to_string(),
            is_affiliate,
            platform.then(platform_form),
        )
    }

    #[test]
    fn the_projects_own_guidance_replaces_everything_else() {
        let signed_in = guidance(true, ("<p>in</p>", "<p>out</p>"), true, true);
        assert!(matches!(signed_in, GetStartedGuidance::Custom(html) if html == "<p>in</p>"));

        let signed_out = guidance(false, ("<p>in</p>", "<p>out</p>"), true, true);
        assert!(matches!(signed_out, GetStartedGuidance::Custom(html) if html == "<p>out</p>"));
    }

    #[test]
    fn guidance_for_the_other_visitor_does_not_apply() {
        assert!(matches!(
            guidance(true, ("", "<p>out</p>"), true, true),
            GetStartedGuidance::LinkedPlatform(_)
        ));
    }

    #[test]
    fn a_platform_project_asks_for_the_account_ahead_of_the_email_advice() {
        assert!(matches!(
            guidance(true, ("", ""), true, true),
            GetStartedGuidance::LinkedPlatform(_)
        ));
        assert!(matches!(
            guidance(true, ("", ""), true, false),
            GetStartedGuidance::Affiliate
        ));
    }

    #[test]
    fn a_project_that_credits_nothing_adds_nothing() {
        assert!(guidance(true, ("", ""), false, false).is_nothing());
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
        check!(html.contains("Log in or sign up on Zooniverse</a>"));
        check!(html.contains("Enter your Zooniverse username</span>"));
        check!(html.contains("Log in to SciStarter to enter your Zooniverse username."));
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
        check!(html.contains("Log in or sign up on iNaturalist</a>"));
        check!(html.contains(r#"placeholder="Enter your iNaturalist username""#));
        check!(html.contains("Connect My Account"));
        check!(html.contains("disabled>Connect My Account"));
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

        check!(
            html.contains(
                "<p class=\"mb-2\">Connect once to track contributions on SciStarter.</p>"
            )
        );
        check!(!html.contains("hosted on"));
    }

    #[test]
    fn zooniverse_says_where_to_find_the_username() {
        let html = platform_form().render_once().unwrap();

        check!(html.contains("the name after the @ under your name on the Zooniverse home page."));
        check!(html.contains("Only classifications made after connecting can be credited."));
    }

    #[test]
    fn a_connected_visitor_is_sent_on_to_the_project() {
        let html = PlatformAccountForm {
            outcome: PlatformAccountOutcome::Saved,
            ..inaturalist_form(signed_in("Stargazer"))
        }
        .render_once()
        .unwrap();

        check!(html.contains("You&rsquo;re connected and ready!"));
        check!(html.contains("data-connected"));
        check!(html.contains(r#"tabindex="-1" autofocus"#));
        check!(html.contains("iNaturalist account: <strong>Stargazer</strong>"));
        check!(html.contains("?change=true"));
        check!(html.contains("New observations appear on your"));
        check!(html.contains(">Start City Nature Challenge<svg"));
        check!(html.contains(r#"href="https://www.zooniverse.org/projects/artifact-inspector""#));
        check!(!html.contains("Connect Your"));
        check!(!html.contains("<input"));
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
        check!(html.contains(r#"value="Stargazer""#));
        check!(html.contains(r#"data-saved="Stargazer""#));
        check!(html.contains("disabled>Connect My Account"));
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
        check!(html.contains("Please enter your iNaturalist username."));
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
        check!(!html.contains("data-connected"));
        check!(html.contains("Zooniverse username not recognized: <strong>Star Gazer</strong>."));
        check!(html.contains(r#"value="Star Gazer""#));
        check!(!html.contains("disabled>Connect My Account"));
        check!(html.contains(">Keep stargazer</button>"));
    }

    #[test]
    fn nothing_new_to_submit_disables_the_button() {
        check!(PlatformAccountForm::submits_nothing("  ", None));
        check!(PlatformAccountForm::submits_nothing(
            " Stargazer ",
            Some("Stargazer")
        ));
        check!(!PlatformAccountForm::submits_nothing("Stargazer", None));
        check!(!PlatformAccountForm::submits_nothing(
            "Stargazer",
            Some("stargazer")
        ));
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
