use crate::request_kind::ClassifiedRequest;
use crate::timestring::TimeString;
use serde::{Deserialize, Serialize};
use ulid::Ulid;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct JoinRequest {
    pub when: String,
    pub entity_id: String,
    pub user_id: String,
    pub active: bool,
    pub consented: Option<String>,
    pub contacted: Option<String>,
    pub notified: bool,
    pub activity: String,
    pub reason: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AffiliateParticipantsRequest {
    pub affiliate_id: Ulid,
    pub start: TimeString,
    pub end: TimeString,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AffiliateParticipantsResponse {
    pub user_ids: Vec<Ulid>,
}

/// Everything the owner of a list needs to know about activity around it.
///
/// The whole aggregate is asked for at once because both halves of it live
/// here: the views come from `activity_log` and the contributions from
/// `participation`, and the split between "since the list was created" and
/// "before" has to be drawn against the same rows.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EntityListStatsRequest {
    pub list_id: Ulid,
    /// When the list was created. Empty when that is unknown, in which case
    /// nothing is claimed to have followed it.
    pub created_at: String,
    /// The entities on the list, as entity ULIDs.
    pub entity_ids: Vec<Ulid>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EntityListParticipant {
    pub user_id: Ulid,
    /// The earliest time this participant opened the list.
    pub first_view: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EntityListContributions {
    pub user_id: Ulid,
    pub entity_id: Ulid,
    /// Contributions on or after the list's creation date.
    pub since_list_creation: i64,
    /// Contributions before it. Added to the above, this is the total.
    pub before_list_creation: i64,
    /// Contributions on or after this participant's first view of the list.
    pub since_viewing: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EntityListStatsResponse {
    pub identified_views: i64,
    pub anonymous_views: i64,
    pub participants: Vec<EntityListParticipant>,
    pub contributions: Vec<EntityListContributions>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AnalyticsQuery {
    pub start_date: String, // ISO 8601 date (YYYY-MM-DD)
    pub end_date: String,   // ISO 8601 date (YYYY-MM-DD)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WeeklyCount {
    pub week_start: String, // ISO 8601 date (YYYY-MM-DD)
    pub count: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DailyCount {
    pub date: String, // ISO 8601 date (YYYY-MM-DD)
    pub count: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MonthlyCount {
    pub month_start: String, // ISO 8601 date (YYYY-MM-DD)
    pub count: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum AnalyticsResponse {
    WeeklyCounts(Vec<WeeklyCount>),
    DailyCounts(Vec<DailyCount>),
    MonthlyCounts(Vec<MonthlyCount>),
    TopPerformers(Vec<TopItemCount>),
    // Future analytics types can be added here:
    // UserActivitySummary(UserActivityData),
    // GeographicBreakdown(Vec<LocationCount>),
    // etc.
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TopPerformersQuery {
    pub start_date: String, // ISO 8601 date (YYYY-MM-DD)
    pub end_date: String,   // ISO 8601 date (YYYY-MM-DD)
    pub criterion: String,  // "views", "clickthroughs", or "participation"
    pub limit: usize,       // number of top performers to return
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TopItemCount {
    pub identifier: String, // Can be path, program_id, or entity_id depending on criterion
    pub count: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RecentActivityRequest {
    pub limit: Option<u32>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RecentActivityItem {
    pub when: String,
    pub action: String,
    pub user_id: Option<String>,
    pub target: Option<String>,
    pub extra: Option<String>,
    pub formatted_description: String,
    pub time_ago: String,
    pub icon: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RecentActivityResponse {
    pub activities: Vec<RecentActivityItem>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GoUrlStatsRequest {
    pub slug: String,
    pub start_date: Option<String>, // ISO 8601 date (YYYY-MM-DD), None = all time
    pub end_date: Option<String>,   // ISO 8601 date (YYYY-MM-DD), None = today
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GoUrlViewEntry {
    pub timestamp: String,
    pub ip_address: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GoUrlChartPoint {
    pub date: String,       // YYYY-MM-DD
    pub date_label: String, // e.g., "Sep 23"
    pub views: i64,
    pub height_percent: f64, // 0-100 for chart display
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GoUrlStatsResponse {
    pub slug: String,
    pub total_views: i64,
    pub views_in_range: i64, // Views within the specified date range
    pub chart_data: Vec<GoUrlChartPoint>,
    pub chart_max_views: i64,
    pub recent_views: Vec<GoUrlViewEntry>,
    pub date_range_start: String, // The actual start date used (for display)
    pub date_range_end: String,   // The actual end date used (for display)
}

// Task Completion Checking
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ArticulateCompletionRequest {
    pub user_id: Ulid,
    pub activity: String, // e.g., "foundations-evolveme", "fundamentos-evolveme"
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ArticulateCompletionResponse {
    pub completed: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProjectParticipationRequest {
    pub user_id: Ulid,
    pub project_id: String, // ULID as string
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProjectParticipationResponse {
    pub participated: bool,
}

/// Per-entity participation summary over a window (for the affiliate-activity
/// staff report). `activity` is the number of participation records in
/// `[first, last)`; `latest` is the most recent participation of all time.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ParticipationSummaryRequest {
    /// Window start (RFC3339, exclusive — matches the legacy report).
    pub first: String,
    /// Window end (RFC3339, exclusive).
    pub last: String,
    /// Entity (project) ULIDs to summarize.
    pub project_ids: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ParticipationSummaryEntry {
    pub project_id: String,
    pub activity: i64,
    pub latest: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ParticipationSummaryResponse {
    pub entries: Vec<ParticipationSummaryEntry>,
}

/// A user's first participation timestamp in each project they participated in
/// (powers the join `when` in the check-join API).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UserFirstParticipationRequest {
    /// The user's ULID.
    pub user_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UserFirstParticipationEntry {
    pub project_id: String,
    /// The earliest participation timestamp for this user+project.
    pub when: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UserFirstParticipationResponse {
    pub entries: Vec<UserFirstParticipationEntry>,
}

/// Participation counts grouped by year and entity, for users whose cached
/// email matches the given filters — for one-off client reports (e.g. Verizon).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ParticipationByEmailRequest {
    /// Substring the email must contain (matched case-insensitively, e.g. "@verizon").
    pub email_contains: String,
    /// Suffix the email must end with (e.g. ".com").
    pub email_ends: String,
    /// Earliest 4-digit year, inclusive (e.g. "2020").
    pub since_year: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ParticipationByEmailEntry {
    pub year: String,
    pub project_id: String,
    pub contributions: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ParticipationByEmailResponse {
    pub entries: Vec<ParticipationByEmailEntry>,
}

// Recording Completions/Participations
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ArticulateCompletionRecord {
    pub user_id: Ulid,
    pub activity: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProjectParticipationRecord {
    pub user_id: Ulid,
    pub project_id: String,
    pub origin: Option<i16>,  // Source of participation (defaults to 0 = web)
    pub when: Option<String>, // Timestamp (defaults to now)
    pub duration: Option<f64>, // Duration in hours (defaults to 1.0)
    pub where_point: Option<String>, // GeoJSON point
    pub magnitude: Option<i32>, // Magnitude/intensity (defaults to 1)
    pub authenticated: Option<bool>, // Whether user was authenticated (defaults to true)
    pub extra: Option<String>, // Extra data (defaults to empty)
    pub fidelity: Option<f64>, // Fidelity score (defaults to 1.0)
    pub task_name: Option<String>, // Task name
}

// Exchange Analytics
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExchangeEvent {
    pub event_id: String,        // ULID
    pub exchange_id: String,     // ULID
    pub user_id: Option<String>, // ULID, None for anonymous
    pub device_id: String,       // Device identifier (persistent)
    pub interaction_id: String,  // Interaction identifier (1 hour expiry)
    pub when_occurred: String,   // TimeString
    pub page: String,            // "home", "project", "results"
    pub page_id: Option<String>, // e.g., project_id
    pub action: String,          // "view", "search", "vote", "save"
    pub extra: Option<String>,   // JSON for additional context
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExchangeEngagementRequest {
    pub exchange_id: String, // ULID
    pub year: Option<i32>,   // None = all time

    /// The projects the exchange lists, whose contributions it counts.
    pub project_ids: Vec<String>, // ULIDs
}

/// An exchange's engagement figures, defined the same way as orrery's
/// (`get_data_engagement` in orrery's src/module/exchange.rs), whose history
/// is carried into the same table.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExchangeEngagementResponse {
    /// Distinct interactions among `views`.
    pub exchange_visits: i32,
    /// Distinct devices.
    pub visitors: i32,
    /// Views of the exchange's home page and its project pages.
    pub views: i32,
    pub saves: i32,
    /// Times a project or event was followed out to its own website.
    pub referrals: i32,
    /// Summed repetitions on the projects the exchange lists.
    pub contributions: i32,
    pub available_years: Vec<i32>,
    pub top_views: Vec<ProjectCount>,
    pub top_saves: Vec<ProjectCount>,
    pub top_referrals: Vec<ProjectCount>,
    /// When the exchange's first event carrying a device id was recorded.
    /// Visits and visitors count only such events, so they run from here.
    pub tracked_since: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProjectCount {
    pub project_id: String, // ULID
    pub count: i32,
}

// Search Analytics

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SearchEvent {
    pub when: String,
    pub device_id: String,
    pub interaction_id: String,
    pub user_id: Option<String>,
    pub query_text: Option<String>,
    pub lat: Option<f64>,
    pub lng: Option<f64>,
    pub location_name: Option<String>,
    pub location_type: Option<String>,
    pub topics: Option<String>,
    pub audiences: Option<String>,
    pub activities: Option<String>,
    pub misc_filters: Option<String>,
    pub show_completed: bool,

    /// Which entity kinds the search covered: `project`, `event`, both joined
    /// by a comma, or `none` when the searcher turned both off.
    #[serde(default)]
    pub kinds: Option<String>,
    #[serde(default)]
    pub show_past: bool,

    /// Earliest event date asked for, as `YYYY-MM-DD`.
    #[serde(default)]
    pub event_start: Option<String>,

    /// Latest event date asked for, as `YYYY-MM-DD`.
    #[serde(default)]
    pub event_end: Option<String>,
    pub page: i32,
    pub result_count: i32,
    pub search_type: String,

    /// How a search with a phrase matched it, as both finders name the
    /// tiers: `all`, `all_prefix`, `most` or `most_prefix`, or `none` when
    /// it found nothing.
    #[serde(default)]
    pub tier: Option<String>,

    /// The words as typed, when the Project Finder read filters from them
    /// and searched with those, and the words left (`query_text`).
    #[serde(default)]
    pub typed: Option<String>,

    /// Whether what was read from the words found nothing, so that the
    /// words as typed were searched instead (and are `query_text`).
    #[serde(default)]
    pub fell_back: bool,

    /// The US states the search was narrowed to, as a JSON array of postal
    /// codes, as `audiences` names its bands.
    #[serde(default)]
    pub states: Option<String>,
}

// External Links - Get or create ULIDs for URLs
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExternalLinksRequest {
    pub slug: String, // Entity slug where links are found
    pub urls: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExternalLinksResponse {
    pub links: std::collections::HashMap<String, ulid::Ulid>, // URL -> ULID
}

/// One hit on a counted address, for `log.clickthrough`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ClickthroughMessage {
    pub when: String,
    pub ip_address: String,
    pub device_id: String,
    pub interaction_id: String,
    pub user_id: Option<String>,
    pub from_path: String,
    pub to_url: String,
    pub link_type: String,
    pub program_id: Option<String>,
    /// A GeoJSON point.
    pub geolocation: String,
    /// The request that reached the address, as it was found to be.
    pub request: ClassifiedRequest,
}

// External Link Clickthrough - Get URL for ULID and record click
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExternalLinkClickthroughRequest {
    pub link_id: ulid::Ulid,
    pub when: Option<String>, // Optional timestamp, defaults to now
    pub ip_address: String,
    pub device_id: String,
    pub interaction_id: String,
    pub user_id: Option<ulid::Ulid>,
    pub link_type: String, // Type of link (e.g., "external_link")
    pub program_id: Option<String>,
    pub geolocation: Option<String>, // Optional GeoJSON point, will be resolved from IP if not provided
    /// The request that followed the link, as it was found to be.
    pub request: ClassifiedRequest,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExternalLinkClickthroughResponse {
    pub url: Option<String>, // None if link_id not found
}

// Share Analytics

/// The social platform a user shared an entity to. Stored as its lowercase
/// string form (`facebook`, `twitter`, `instagram`, `linkedin`) in the
/// `share_events` log table, and parsed from the share-click endpoint path so
/// only known platforms are recorded.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, strum::Display, strum::EnumString,
)]
#[strum(serialize_all = "lowercase")]
pub enum SharePlatform {
    Facebook,
    Twitter,
    Instagram,
    LinkedIn,
}

// Wall of Fame Contributors

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ContributorsRequest {
    pub mode: Option<String>,
    pub page: Option<i32>,
    pub letter: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ContributorEntry {
    pub name: Option<String>,
    pub act: Option<String>,
    pub project: Option<String>,
    pub organization: Option<String>,
    #[serde(rename = "entity__slug")]
    pub entity_slug: Option<String>,
    pub date: Option<String>,
    #[serde(default)]
    pub featured: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ContributorsResponse {
    pub contributors: Vec<ContributorEntry>,
    pub pages: i32,
}

// Acts of Science / Citizen Science Month

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[repr(i16)]
pub enum ActsOfScienceSource {
    Empty = 0,
    Form = 1,
    Affiliate = 2,
    Incidental = 3,
    Admin = 4,
    GoogleForm = 5,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ActsOfScienceCreateRequest {
    pub user_id: Option<Ulid>,
    pub email: Option<String>,
    pub country: Option<String>,
    pub newsletter: bool,
    pub name: Option<String>,
    pub contributions: i64,
    pub act: Option<String>,
    pub organization: Option<String>,
    pub num_others: i64,
    pub others: Option<String>,
    pub project: Option<String>,
    pub notes: Option<String>,
    pub source: ActsOfScienceSource,
    pub entity_slug: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ActsOfScienceCreateResponse {
    pub act_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ActsToDateRequest {
    pub year: Option<i32>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ActsToDateResponse {
    pub date: String,
    pub number: i64,
    pub date_reached: Option<String>,
}

/// Request a per-user contribution overview (total count plus a small
/// list of recent contributions). Used by the dashboard overview page.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UserParticipationRequest {
    pub user_id: Ulid,
    /// Maximum number of recent contributions to return.
    pub recent_limit: i64,
    /// When positive, also count the user's contributions within this
    /// many days and return it as `recent_count`.
    #[serde(default)]
    pub recent_days: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UserParticipationEntry {
    pub entity_id: String,
    pub when: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UserParticipationResponse {
    pub total: i64,
    pub recent: Vec<UserParticipationEntry>,
    /// Number of contributions within the requested `recent_days`
    /// window. Zero when no window was requested.
    #[serde(default)]
    pub recent_count: i64,
}

/// Request a per-entity breakdown of the user's contributions within
/// the trailing `days` window. Used by the dashboard's participant
/// panel to show recent activity per affiliate project.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UserParticipationBreakdownRequest {
    pub user_id: Ulid,
    pub days: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UserParticipationBreakdownEntry {
    pub entity_id: String,
    pub count: i64,
}

/// Entries are sorted by descending count, ties broken by entity id.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UserParticipationBreakdownResponse {
    pub entries: Vec<UserParticipationBreakdownEntry>,
}

/// Request the timestamp of the user's most recent page view: when this
/// user was last seen.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UserLastViewRequest {
    pub user_id: Ulid,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UserLastViewResponse {
    /// RFC 3339 timestamp of the most recent page view, or `None` if the
    /// user has no recorded page views.
    pub when: Option<String>,
}

/// Request the number of unique participants for a project.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProjectMemberCountRequest {
    pub project_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProjectMemberCountResponse {
    pub count: i64,
}

/// Request a project's like count, and optionally whether a given user has liked it.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProjectLikesRequest {
    pub project_id: String,
    pub user_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProjectLikesResponse {
    pub count: i64,
    pub liked: bool,
}

/// `log.project_likers`: the members who like a project. A like from
/// someone signed out names nobody, and is left out.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProjectLikersRequest {
    pub project_id: Ulid,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProjectLikersResponse {
    pub user_ids: Vec<Ulid>,
}

/// Set a user's like state on a project, or with no user, add a like from
/// someone signed out, as orrery takes one: each is a like of its own, and
/// can't be taken back. Returns the updated count and state.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RatingSetRequest {
    pub project_id: String,
    pub user_id: Option<String>,
    pub liked: bool,
}

/// A single public review for display.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReviewEntry {
    pub user_id: String,
    pub text: String,
    pub when: String,
}

/// Request a project's public reviews (most recent first) and total public count.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProjectReviewsRequest {
    pub project_id: String,
    pub limit: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProjectReviewsResponse {
    pub reviews: Vec<ReviewEntry>,
    pub count: i64,
}

/// All-time click totals for a set of go-links (`log.gourl_totals`).
///
/// One request for the whole set, because the callers that want this — the
/// grant ledger's "kit downloads" indicator, for one — care about the sum
/// across a named group of links, not about any one of them.
#[derive(Debug, Default, Clone, Serialize, Deserialize)]
pub struct GoUrlTotalsRequest {
    pub slugs: Vec<String>,
}

#[derive(Debug, Default, Clone, Serialize, Deserialize)]
pub struct GoUrlTotalsResponse {
    /// Clicks across every named link. Links with no clicks contribute zero.
    pub total: i64,
}

/// Per-person, per-project participation counts (`log.participation_by_users`).
///
/// Backs the curated-page staff report, which is a grid of people against the
/// projects on one page. Both lists are supplied because that grid is the
/// question: counts for every project a person ever touched would be a much
/// larger answer to a question nobody asked.
#[derive(Debug, Default, Clone, Serialize, Deserialize)]
pub struct ParticipationByUsersRequest {
    pub user_ids: Vec<String>,
    pub project_ids: Vec<String>,

    /// Counted by the day too, in UTC, of each record's `when`, as the SSA
    /// progress report dates contributions; each entry then has its `day`.
    #[serde(default)]
    pub by_day: bool,

    /// Leaving out the records that report joining a project rather than
    /// contributing to it (`ParticipationRow::JOIN_TASK_NAMES` in the log
    /// service), as the SSA progress report and the first-contribution
    /// email count contributions.
    #[serde(default)]
    pub contributions_only: bool,
}

/// One person's participation in one project, on one day when asked
/// `by_day`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ParticipationByUsersEntry {
    pub user_id: String,
    pub project_id: String,

    /// `YYYY-MM-DD`, in UTC, when asked `by_day`.
    #[serde(default)]
    pub day: Option<String>,

    /// Participation records, one per repetition — the same unit the affiliate
    /// activity report counts.
    pub count: i64,
}

#[derive(Debug, Default, Clone, Serialize, Deserialize)]
pub struct ParticipationByUsersResponse {
    /// Only non-zero pairs; a person who did nothing in a project is absent.
    pub entries: Vec<ParticipationByUsersEntry>,
}

/// Who has reviewed any of these projects (`log.reviewers_by_projects`).
///
/// Backs the staff "interested people" report. Private reviews count: the
/// report is about who cared enough to write about a project, not about what
/// the public can read.
#[derive(Debug, Default, Clone, Serialize, Deserialize)]
pub struct ReviewersByProjectsRequest {
    pub project_ids: Vec<String>,
}

#[derive(Debug, Default, Clone, Serialize, Deserialize)]
pub struct ReviewersByProjectsResponse {
    /// Distinct user ids, in no particular order.
    pub user_ids: Vec<String>,
}

/// Create or update a user's review of a project, which replaces any they
/// wrote before, private or not as they say this time. Returns the stored
/// entry.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReviewSetRequest {
    pub project_id: String,
    pub user_id: String,
    pub text: String,
    /// Whether the review is kept from readers: stored, but not shown.
    pub private: bool,
}

/// Whether a user's review of a project is kept private
/// (`log.review_kept_private`): what their next one, which replaces it, is
/// unless they say otherwise. The answer is a bare `bool`, false when
/// they've written none.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReviewKeptPrivateRequest {
    pub project_id: String,
    pub user_id: String,
}

/// An update to a page, as the activity log records it.
///
/// When a page was last updated is when the latest of these was logged
/// against its target -- the project, event, piece of content or community
/// it shows -- which is what `log.last_changed` reports, and nothing keeps an
/// `updated` column of its own. So every way of updating a page logs one of
/// these, and an action that is not one of them does not count.
///
/// Who updates a page depends on what it shows. A project or an event is
/// updated by its own people, by the import it came from, or by orrery
/// saying so; what staff do to one is [`Housekeeping`]. Content pages and
/// communities are staff's own, so staff edits to them are updates.
/// Publishing is never an update, whatever the page.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PageChange {
    ProjectCreate,
    ProjectEdit,
    EventCreate,
    EventEdit,
    /// The content of a content page or a page-builder page was stored.
    ContentEdit,
    /// An entity, the address of a page, was created or changed. For the
    /// page of a project or an event that is housekeeping instead.
    EntityCreate,
    EntityUpdate,
    CommunityCreate,
    CommunityUpdate,
}

impl PageChange {
    pub const ALL: [PageChange; 9] = [
        PageChange::ProjectCreate,
        PageChange::ProjectEdit,
        PageChange::EventCreate,
        PageChange::EventEdit,
        PageChange::ContentEdit,
        PageChange::EntityCreate,
        PageChange::EntityUpdate,
        PageChange::CommunityCreate,
        PageChange::CommunityUpdate,
    ];

    /// The action the change is logged as.
    pub const fn action(self) -> &'static str {
        match self {
            PageChange::ProjectCreate => "project-create",
            PageChange::ProjectEdit => "project-edit",
            PageChange::EventCreate => "event-create",
            PageChange::EventEdit => "event-edit",
            PageChange::ContentEdit => "content-edit",
            PageChange::EntityCreate => "entity-create",
            PageChange::EntityUpdate => "entity-update",
            PageChange::CommunityCreate => "community-create",
            PageChange::CommunityUpdate => "community-update",
        }
    }
}

impl From<PageChange> for String {
    fn from(change: PageChange) -> String {
        change.action().to_string()
    }
}

/// A change to a page that is not an update to it, logged so that it is on
/// record without the page being taken to have been updated: it is not a
/// [`PageChange`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Housekeeping {
    /// Staff edits to a project and other upkeep of it, such as affiliate
    /// linking, whether made here or reported by the orrery sync. Its edit
    /// history shows these beside the updates.
    Project,
    /// The same, for an event.
    Event,
    /// A reviewer approved a project.
    ProjectPublish,
    /// A page was published or unpublished.
    EntityPublish,
    EntityUnpublish,
}

impl Housekeeping {
    /// The action the change is logged as.
    pub const fn action(self) -> &'static str {
        match self {
            Housekeeping::Project => "project-housekeeping",
            Housekeeping::Event => "event-housekeeping",
            Housekeeping::ProjectPublish => "project-publish",
            Housekeeping::EntityPublish => "entity-publish",
            Housekeeping::EntityUnpublish => "entity-unpublish",
        }
    }
}

impl From<Housekeeping> for String {
    fn from(change: Housekeeping) -> String {
        change.action().to_string()
    }
}

/// Ask when each of `targets` last changed.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LastChangedRequest {
    pub targets: Vec<Ulid>,
}

impl LastChangedRequest {
    /// The most targets one request may name, which keeps the request and
    /// its response well inside one NATS message.
    pub const MAX_TARGETS: usize = 1000;
}

/// When each target that has a [`PageChange`] logged against it last
/// changed. A target with none is left out.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LastChangedResponse {
    pub changes: Vec<LastChange>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LastChange {
    pub target: Ulid,
    pub when: TimeString,
}

/// Ask who last edited a project and when (`log.last_edits`), as staff are
/// told on its page: its own people's last update, and staff's last upkeep.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LastEditsRequest {
    pub target: Ulid,
}

/// The last edits to a project: the last [`PageChange`] logged against it,
/// and the last [`Housekeeping::Project`]. Each is `None` when there's none.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct LastEdits {
    pub update: Option<Edit>,
    pub housekeeping: Option<Edit>,
}

/// An edit, as the log has it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Edit {
    pub when: TimeString,
    /// Who made it, when the log knows.
    pub user_id: Option<Ulid>,
}

/// Request the recent edit log for a project or event (staff view).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EditLogRequest {
    pub target_id: String,
    pub limit: i64,
}

/// A single entry in the edit log.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EditLogEntry {
    pub when: String,
    pub user_id: String,
    pub field: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EditLogResponse {
    pub entries: Vec<EditLogEntry>,
}

/// The accounts whose last activity has moved since `since`.
///
/// Asked by the Constant Contact sweep so it knows whose copy of the
/// last-active date has gone stale. Activity is this service's concept and
/// deliberately lives nowhere else, so the sweep polls rather than reading a
/// column of its own.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UsersActiveSinceRequest {
    pub since: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UsersActiveSinceResponse {
    pub user_ids: Vec<String>,
}

/// When each of `user_ids` was last active.
///
/// Batched because the sweep asks once per run for the whole batch it is about
/// to push, rather than once per account.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LastActiveForRequest {
    pub user_ids: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LastActiveEntry {
    pub user_id: String,
    /// The latest moment the account was seen, as a timestamp. Callers that
    /// want a date take the date part; the sweep does, which is what keeps a
    /// day of browsing from looking like a change on every page view.
    pub when: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LastActiveForResponse {
    pub entries: Vec<LastActiveEntry>,
}

/// One calendar year's site-wide engagement totals, as shown on `/data`.
///
/// `year` selects the year to report on; `None` asks for the most recent
/// calendar year that has fully elapsed.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AnnualEngagementRequest {
    pub year: Option<i32>,
}

/// The four engagement counts for a year.
///
/// A year the legacy site recorded is answered from its own final tally
/// rather than from this system's logs, because for those years our tables
/// hold a synchronized copy of the same events and the copy is neither
/// complete nor free of duplicates. See `legacy_engagement` in the log
/// service's migrations.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AnnualEngagementResponse {
    pub year: i32,
    /// Pages visited.
    pub views: i64,
    /// Projects saved for later.
    pub saves: i64,
    /// Visits sent on to a project's own site.
    pub referrals: i64,
    /// Records submitted to affiliate projects.
    pub contributions: i64,
}

// ============================================================================
// Zooniverse bridge projects
// ============================================================================

/// One of the Zooniverse accounts SciStarter reads classifications as, and
/// which one a project is read as. Mirrors orrery's
/// `ZooniverseProject.Reader`, and is spelled as it is.
///
/// Panoptes only hands a project's classifications to an account the
/// project team has made a collaborator, and each team granted that to
/// whichever account it was given, so each project is read as that one.
/// Teams are never asked to move from one to the other.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
#[cfg_attr(feature = "database", derive(sqlx::Type))]
#[cfg_attr(feature = "database", sqlx(rename_all = "lowercase"))]
pub enum ZooniverseReader {
    /// The account the bridge has used from the start, which is Daniel
    /// Arbuckle's own. Every project connected before SciStarter had an
    /// account of its own is read as this one.
    Legacy,

    /// SciStarter's own account (login `scistarter`), which new projects are
    /// connected to.
    Scistarter,
}

impl ZooniverseReader {
    pub const ALL: [ZooniverseReader; 2] = [ZooniverseReader::Legacy, ZooniverseReader::Scistarter];

    /// The reader a project is connected with unless a check finds its team
    /// made the other account a collaborator: SciStarter's, since that is
    /// the login project leaders are given.
    pub const DEFAULT: ZooniverseReader = ZooniverseReader::Scistarter;

    /// The stored and serialized spelling.
    pub fn as_str(self) -> &'static str {
        match self {
            ZooniverseReader::Legacy => "legacy",
            ZooniverseReader::Scistarter => "scistarter",
        }
    }

    /// How staff are shown the account.
    pub fn label(self) -> &'static str {
        match self {
            ZooniverseReader::Legacy => {
                "Daniel Arbuckle's account (projects connected before 2026-11)"
            }
            ZooniverseReader::Scistarter => "SciStarter's account",
        }
    }
}

/// One Zooniverse project the bridge credits, as `log.zooniverse.admin.list`
/// lists it.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ZooniverseProject {
    /// The project's Panoptes id, which is what identifies it: the bridge's
    /// progress through its classifications belongs to it.
    pub zooniverse_id: i64,

    /// The SciStarter project its classifications are credited to.
    pub entity_id: Ulid,

    pub reader: ZooniverseReader,

    /// Kept in orrery's admin and copied here, so that a change made here
    /// would last only until the next copy. False once hydra is the primary,
    /// when every project is kept here.
    pub orrery_owns: bool,

    /// The last classification the bridge has read, or 0 if it has read
    /// none. A project whose number stops moving while people classify on
    /// it is usually read as an account its team didn't make a
    /// collaborator.
    pub last_classification_id: i64,
}

/// Ask `log.zooniverse.admin.add` to connect a Zooniverse project.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ZooniverseProjectAdd {
    pub entity_id: Ulid,
    pub zooniverse_id: i64,
    pub reader: ZooniverseReader,
}

/// The answer to `log.zooniverse.admin.add`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum ZooniverseProjectAdded {
    Added(ZooniverseProject),

    /// The Panoptes project is connected already, as this.
    AlreadyConnected(ZooniverseProject),

    /// A Panoptes id is a positive number.
    InvalidProjectId,

    /// Panoptes didn't confirm that the reader asked for can read the
    /// project, as this says: a project connected that way would stall
    /// without a word, so it is refused.
    NotGranted(ZooniverseAccess),
}

/// Ask `log.zooniverse.admin.update` to change what a connected project is
/// credited to or read as.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ZooniverseProjectUpdate {
    pub zooniverse_id: i64,
    pub entity_id: Ulid,
    pub reader: ZooniverseReader,
}

/// The answer to `log.zooniverse.admin.update`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum ZooniverseProjectUpdated {
    Updated(ZooniverseProject),

    /// No project with that Panoptes id is connected.
    NotFound,

    /// The project is kept in orrery's admin; see
    /// [`ZooniverseProject::orrery_owns`].
    OrreryOwns(ZooniverseProject),

    /// The project was to be read as an account that can't read it; see
    /// [`ZooniverseProjectAdded::NotGranted`].
    NotGranted(ZooniverseAccess),
}

/// Ask `log.zooniverse.admin.delete` to disconnect a project. One orrery owns
/// is left alone. The bridge keeps its progress through the project's
/// classifications, so connecting it again carries on from there.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ZooniverseProjectDelete {
    pub zooniverse_id: i64,
}

/// Ask `log.zooniverse.admin.access` what Panoptes says about reading a
/// project as each reader. Answered with one [`ZooniverseAccess`] per reader,
/// in [`ZooniverseReader::ALL`] order.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ZooniverseAccessRequest {
    pub zooniverse_id: i64,
}

/// The project roles Panoptes reads a project's classifications out to.
pub const ZOONIVERSE_COLLABORATOR_ROLES: [&str; 2] = ["owner", "collaborator"];

/// What Panoptes says about reading one project as one reader. Mirrors
/// orrery's `bridge.platforms.ZooniverseAccess`.
///
/// Lacking access isn't an error on Panoptes -- the classifications come
/// back as empty pages -- so this asks about the account's roles on the
/// project directly.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ZooniverseAccess {
    pub reader: ZooniverseReader,

    /// The account the reader's application acts as, which is the one a
    /// project team has to make a collaborator.
    pub account: Option<crate::message::user::ZooniverseAccount>,

    /// The account's roles on the project, in order.
    pub roles: Vec<String>,

    /// Whether a page of the project's classifications came back with any
    /// on it. Only asked for when the roles grant access; a project nobody
    /// has classified on yet reads as empty even then.
    pub readable: bool,

    /// Why Panoptes couldn't be asked all of it.
    pub trouble: Option<String>,
}

impl ZooniverseAccess {
    /// Whether the account's roles let it read the project's
    /// classifications.
    pub fn granted(&self) -> bool {
        self.roles
            .iter()
            .any(|role| ZOONIVERSE_COLLABORATOR_ROLES.contains(&role.as_str()))
    }

    /// Whether Panoptes answered every question and the answer is that the
    /// project can be read: what connecting a project as this reader, or
    /// moving it to this one, requires.
    pub fn connectable(&self) -> bool {
        self.trouble.is_none() && self.granted()
    }
}

/// Where log-service announces the projects its Zooniverse bridge credits,
/// as the same `Vec<Ulid>` that `log.zooniverse.projects` answers with,
/// whenever they may have changed. Every frontend instance listens, so a
/// newly connected project is offered to visitors at once.
pub const ZOONIVERSE_PROJECTS_ANNOUNCED: &str = "log.zooniverse.announce.projects";
