use serde::{Deserialize, Serialize};
use ulid::Ulid;

use crate::{linked_platform::LinkedPlatform, message::email::EmailRecipient};

/// Full self-readable view of a user's profile. Returned by
/// `user.profile.get` for the user themselves or for staff.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UserProfile {
    pub user_id: Ulid,
    pub handle: String,
    pub first_name: String,
    pub last_name: String,
    pub primary_email: String,
    pub image: Option<String>,
    pub bio: Option<String>,
    pub birthday: Option<String>,
    pub gender: Option<String>,
    pub zipcode: Option<String>,
    pub country: Option<String>,
    pub country_code: String,
    pub mailing_address: Option<String>,
    pub facebook_url: Option<String>,
    pub twitter_profile: Option<String>,
    /// "@name", as [`crate::social::Network::stored`] keeps it.
    pub instagram_profile: Option<String>,
    pub home_page: Option<String>,
    pub inat_username: Option<String>,
    pub zooniverse_username: String,
    pub orcid: Option<String>,
    pub degree: Option<String>,
    pub ethnicity: Option<String>,
    pub income: Option<String>,
    pub scientist: bool,
    pub educator: bool,
    pub ambassador: Option<String>,
    pub public: bool,
    pub protected: bool,
    pub accept_emails: bool,
    pub newsletter: bool,
    pub accept_messages: bool,
    pub track_contributions: bool,
    pub ai_opt_out: bool,
    pub date_joined: String,
    pub point: Option<String>,
    pub extra_skills: String,
    pub extra_tools: String,
}

impl UserProfile {
    /// The username this account has named on `platform`, or "" if none.
    pub fn platform_username(&self, platform: LinkedPlatform) -> &str {
        match platform {
            LinkedPlatform::INaturalist => self.inat_username.as_deref().unwrap_or(""),
            LinkedPlatform::Zooniverse => &self.zooniverse_username,
        }
    }
}

/// Fields that the user is allowed to update on their own profile.
/// Sent via `user.profile.save`. Fields wrapped in `Option` are only
/// updated when `Some(_)`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UserProfileUpdate {
    pub user_id: Ulid,
    pub handle: Option<String>,
    pub first_name: Option<String>,
    pub last_name: Option<String>,
    pub image: Option<String>,
    pub bio: Option<String>,
    pub birthday: Option<String>,
    pub gender: Option<String>,
    pub zipcode: Option<String>,
    pub country: Option<String>,
    pub country_code: Option<String>,
    pub mailing_address: Option<String>,
    pub facebook_url: Option<String>,
    pub twitter_profile: Option<String>,
    pub instagram_profile: Option<String>,
    pub home_page: Option<String>,
    pub inat_username: Option<String>,
    pub zooniverse_username: Option<String>,
    pub orcid: Option<String>,
    pub degree: Option<String>,
    pub ethnicity: Option<String>,
    pub income: Option<String>,
    pub scientist: Option<bool>,
    pub educator: Option<bool>,
    pub public: Option<bool>,
    pub protected: Option<bool>,
    pub accept_emails: Option<bool>,
    pub newsletter: Option<bool>,
    pub accept_messages: Option<bool>,
    pub track_contributions: Option<bool>,
    pub ai_opt_out: Option<bool>,
    pub extra_skills: Option<String>,
    pub extra_tools: Option<String>,
}

impl UserProfileUpdate {
    /// An update for `user_id` that changes nothing until fields are set.
    pub fn unchanged(user_id: Ulid) -> Self {
        UserProfileUpdate {
            user_id,
            handle: None,
            first_name: None,
            last_name: None,
            image: None,
            bio: None,
            birthday: None,
            gender: None,
            zipcode: None,
            country: None,
            country_code: None,
            mailing_address: None,
            facebook_url: None,
            twitter_profile: None,
            instagram_profile: None,
            home_page: None,
            inat_username: None,
            zooniverse_username: None,
            orcid: None,
            degree: None,
            ethnicity: None,
            income: None,
            scientist: None,
            educator: None,
            public: None,
            protected: None,
            accept_emails: None,
            newsletter: None,
            accept_messages: None,
            track_contributions: None,
            ai_opt_out: None,
            extra_skills: None,
            extra_tools: None,
        }
    }

    /// Name the account's username on `platform`.
    pub fn with_platform_username(mut self, platform: LinkedPlatform, username: String) -> Self {
        match platform {
            LinkedPlatform::INaturalist => self.inat_username = Some(username),
            LinkedPlatform::Zooniverse => self.zooniverse_username = Some(username),
        }
        self
    }
}

/// Privacy-respecting public view of a user. Returned by
/// `user.profile.public_get`.
///
/// The `visibility` field describes whether the viewer is allowed to
/// see profile content at all. When `Restricted`, every identifying
/// field has already been emptied — `handle` reads as the private
/// placeholder and `image` is `None` — so a consumer can render the
/// whole struct without checking `visibility` first.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PublicProfile {
    pub user_id: Ulid,
    pub handle: String,
    pub visibility: PublicProfileVisibility,
    pub first_name: String,
    pub last_name: String,
    pub image: Option<String>,
    pub bio: Option<String>,
    pub home_page: Option<String>,
    pub facebook_url: Option<String>,
    pub twitter_profile: Option<String>,
    pub instagram_profile: Option<String>,
    pub inat_username: Option<String>,
    pub zooniverse_username: Option<String>,
    pub orcid: Option<String>,
    pub scientist: bool,
    pub educator: bool,
    pub ambassador: Option<String>,
    pub date_joined: String,
    /// Whether the account can be written to. A restricted profile doesn't
    /// say, and reads as though it can't.
    pub accept_messages: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum PublicProfileVisibility {
    Public,
    Restricted,
}

/// Application status for an ambassador application. Numeric values
/// match orrery's `APP_STATUS_CHOICES` for cross-system consistency.
/// (orrery's retired `Withdrawn = 9999` is intentionally omitted —
/// withdrawal is now handled by demoting the application to `Champion`.)
///
/// `Champion` and `Ambassador` are levers rather than notes: staff demote for a
/// hiatus and promote again on return, and orrery's state machine sets them
/// back when it moves of its own accord. They are each other's inverse, so
/// every variant here has to exist for the two systems to read the same row the
/// same way — an unlisted value decodes as `UnderReview`, which would read a
/// serving Ambassador as an unexamined applicant.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[repr(i64)]
pub enum AmbassadorAppStatus {
    UnderReview = 0,
    Accepted = 1,
    Rejected = 2,
    Flagged = 3,
    Ineligible = 4,
    Champion = 5,
    Ambassador = 6,
}

impl AmbassadorAppStatus {
    pub fn from_i64(v: i64) -> Self {
        match v {
            1 => AmbassadorAppStatus::Accepted,
            2 => AmbassadorAppStatus::Rejected,
            3 => AmbassadorAppStatus::Flagged,
            4 => AmbassadorAppStatus::Ineligible,
            5 => AmbassadorAppStatus::Champion,
            6 => AmbassadorAppStatus::Ambassador,
            _ => AmbassadorAppStatus::UnderReview,
        }
    }

    pub fn as_i64(self) -> i64 {
        self as i64
    }

    /// Human-readable label (matches orrery's `APP_STATUS_CHOICES`).
    pub fn label(self) -> &'static str {
        match self {
            AmbassadorAppStatus::UnderReview => "Under review",
            AmbassadorAppStatus::Accepted => "Accepted",
            AmbassadorAppStatus::Rejected => "Rejected",
            AmbassadorAppStatus::Flagged => "Flagged",
            AmbassadorAppStatus::Ineligible => "Ineligible",
            AmbassadorAppStatus::Champion => "Champion",
            AmbassadorAppStatus::Ambassador => "Ambassador",
        }
    }

    /// All variants, in menu order, for building selects in the admin grid.
    pub fn all() -> &'static [AmbassadorAppStatus] {
        &[
            AmbassadorAppStatus::UnderReview,
            AmbassadorAppStatus::Accepted,
            AmbassadorAppStatus::Rejected,
            AmbassadorAppStatus::Flagged,
            AmbassadorAppStatus::Ineligible,
            AmbassadorAppStatus::Champion,
            AmbassadorAppStatus::Ambassador,
        ]
    }
}

impl Default for AmbassadorAppStatus {
    fn default() -> Self {
        AmbassadorAppStatus::UnderReview
    }
}

/// Third-party background-screening status for an ambassador application.
/// Numeric values match orrery's `SCREENING_STATUS_CHOICES`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[repr(i64)]
pub enum AmbassadorScreeningStatus {
    ToVerify = 0,
    Verified = 1,
    Flagged = 2,
    Failed = 3,
    International = 4,
}

impl AmbassadorScreeningStatus {
    pub fn from_i64(v: i64) -> Self {
        match v {
            1 => AmbassadorScreeningStatus::Verified,
            2 => AmbassadorScreeningStatus::Flagged,
            3 => AmbassadorScreeningStatus::Failed,
            4 => AmbassadorScreeningStatus::International,
            _ => AmbassadorScreeningStatus::ToVerify,
        }
    }

    pub fn as_i64(self) -> i64 {
        self as i64
    }

    /// Human-readable label (matches orrery's `SCREENING_STATUS_CHOICES`).
    pub fn label(self) -> &'static str {
        match self {
            AmbassadorScreeningStatus::ToVerify => "To verify",
            AmbassadorScreeningStatus::Verified => "Verified",
            AmbassadorScreeningStatus::Flagged => "Flagged",
            AmbassadorScreeningStatus::Failed => "Failed",
            AmbassadorScreeningStatus::International => "International",
        }
    }

    /// All variants, in menu order, for building selects in the admin grid.
    pub fn all() -> &'static [AmbassadorScreeningStatus] {
        &[
            AmbassadorScreeningStatus::ToVerify,
            AmbassadorScreeningStatus::Verified,
            AmbassadorScreeningStatus::Flagged,
            AmbassadorScreeningStatus::Failed,
            AmbassadorScreeningStatus::International,
        ]
    }
}

impl Default for AmbassadorScreeningStatus {
    fn default() -> Self {
        AmbassadorScreeningStatus::ToVerify
    }
}

/// Full state of a user's ambassador application. Returned by
/// `user.ambassador.get`. If the user has not yet started an
/// application the handler returns a default-valued record (status =
/// UnderReview, all text fields empty, `submitted` = None).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AmbassadorApplication {
    pub user_id: Ulid,
    pub bio: String,
    pub city: String,
    pub state: String,
    pub contact_email: String,
    pub youtube_video_url: String,
    // Full applicant field set (backs the public apply-form prefill).
    pub phone: String,
    pub tee_size: String,
    pub self_description: String,
    pub handles: String,
    pub experience: String,
    pub motivation: String,
    pub related: String,
    pub vision: String,
    pub community_access: String,
    pub introduction: String,
    pub introduction_other: String,
    pub questions: String,
    pub signature_name: String,
    /// Comma-joined multi-selects (mirrors orrery's list fields).
    pub gender: String,
    pub ethnicity: String,
    pub activities: String,
    pub citscimonth: bool,
    pub background_check: bool,
    pub conduct: bool,
    pub birthdate: Option<String>,
    pub signature_date: Option<String>,
    pub draft: bool,
    pub app_status: AmbassadorAppStatus,
    pub submitted: Option<String>,
    pub updated_at: String,
}

/// One row of the staff ambassador-processing grid. Returned (as a `Vec`) by
/// `user.ambassador.list`. Carries the read-only applicant identity/contact
/// columns plus every staff-editable review field, mirroring orrery's
/// `AmbassadorApplicationAdmin` list. `in_directory` is the derived "passed"
/// state (accepted + screening verified) that puts the user in the public
/// directory.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AmbassadorApplicationRow {
    pub user_id: Ulid,
    // Read-only applicant identity / contact
    pub name: String,
    pub handle: String,
    pub email: String,
    pub city: String,
    pub state: String,
    pub phone: String,
    pub birthdate: Option<String>,
    pub tee_size: String,
    pub gender: String,
    pub ethnicity: String,
    pub in_directory: bool,
    pub submitted: Option<String>,
    pub updated_at: String,
    // Staff-editable review fields
    pub marked: bool,
    pub archived: bool,
    pub hidden: bool,
    pub draft: bool,
    pub cohort: i64,
    pub app_status: AmbassadorAppStatus,
    pub screening_status: AmbassadorScreeningStatus,
    pub verified: Option<String>,
    pub rejection_sent: bool,
    pub welcome_sent: bool,
    pub orientation: Option<String>,
    pub kit_sent: Option<String>,
    pub survey: bool,
    pub handles: String,
    pub reviewers: String,
    pub notes: String,
}

/// A staff review edit of an ambassador application, sent via
/// `user.ambassador.review`. Setting these fields drives the native ambassador
/// state machine (mirrors orrery's `ambassador_application_pre_save`): granting
/// or revoking the Certified Ambassador badge, moving the applicant into or out
/// of the public directory, and demoting to Champion. Every field is present so
/// the grid can submit a full row; the handler diffs against the stored record.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AmbassadorReviewUpdate {
    pub user_id: Ulid,
    pub marked: bool,
    pub archived: bool,
    pub hidden: bool,
    pub draft: bool,
    pub cohort: i64,
    pub app_status: AmbassadorAppStatus,
    pub screening_status: AmbassadorScreeningStatus,
    pub verified: Option<String>,
    pub rejection_sent: bool,
    pub welcome_sent: bool,
    pub orientation: Option<String>,
    pub kit_sent: Option<String>,
    pub survey: bool,
    pub handles: String,
    pub reviewers: String,
    pub notes: String,
}

/// A filter that can require a boolean column to be true, require it to be
/// false, or not constrain it. Mirrors orrery's staff-browser `TriState`, and
/// renders as the same three-option select.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TriState {
    #[default]
    Any,
    Yes,
    No,
}

impl TriState {
    pub fn as_bool(self) -> Option<bool> {
        match self {
            TriState::Any => None,
            TriState::Yes => Some(true),
            TriState::No => Some(false),
        }
    }

    pub fn is_any(self) -> bool {
        matches!(self, TriState::Any)
    }

    pub fn is_yes(self) -> bool {
        matches!(self, TriState::Yes)
    }

    pub fn is_no(self) -> bool {
        matches!(self, TriState::No)
    }
}

/// Whether a nullable date column is set at all, irrespective of its value.
/// Separate from [`TriState`] because it compiles to `IS NULL` / `IS NOT NULL`
/// rather than an equality test.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DatePresence {
    #[default]
    Any,
    Present,
    Absent,
}

impl DatePresence {
    pub fn is_any(self) -> bool {
        matches!(self, DatePresence::Any)
    }

    pub fn is_present(self) -> bool {
        matches!(self, DatePresence::Present)
    }

    pub fn is_absent(self) -> bool {
        matches!(self, DatePresence::Absent)
    }
}

/// Filters for the staff ambassador grid, mirroring orrery's
/// `/staff/ambassadors/applications`. Applied in SQL by user-service rather
/// than over the returned rows, so the grid pages rather than shipping the
/// whole table.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct AmbassadorFilters {
    /// Restricts to a single applicant. Used to re-fetch one row after an
    /// inline save.
    pub user_id: Option<Ulid>,

    pub archived: TriState,
    pub draft: TriState,
    pub hidden: TriState,
    pub marked: TriState,
    pub welcome_sent: TriState,
    pub rejection_sent: TriState,
    pub survey: TriState,
    pub citscimonth: TriState,
    pub background_check: TriState,
    pub conduct: TriState,
    pub in_directory: TriState,

    pub cohort: Vec<i64>,
    pub app_status: Vec<i64>,
    pub screening_status: Vec<i64>,

    pub verified_presence: DatePresence,
    pub orientation_presence: DatePresence,
    pub kit_sent_presence: DatePresence,
    pub renewal_date_presence: DatePresence,

    pub submitted_from: String,
    pub submitted_to: String,
    pub verified_from: String,
    pub verified_to: String,
    pub renewal_date_from: String,
    pub renewal_date_to: String,

    /// Matched across name, handle and contact email at once.
    pub search: String,
    pub city: String,
    pub state: String,
    pub phone: String,
    pub tee_size: String,
    pub gender: String,
    pub ethnicity: String,
    pub handles: String,
    pub reviewers: String,
    pub notes: String,
}

/// Request for `user.ambassador.list`: which applications, and which page.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct AmbassadorListRequest {
    pub filters: AmbassadorFilters,
    /// 1-based. Zero or absent means the first page.
    pub page: i64,
    /// Zero means "every match, unpaged" — used by the CSV export.
    pub per_page: i64,
}

/// Response for `user.ambassador.list`: one page plus the total it came from.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AmbassadorListResponse {
    pub rows: Vec<AmbassadorApplicationRow>,
    pub total: i64,
}

/// One month's arrivals at one milestone, for the Moore Foundation ledger
/// (`user.moore.buckets`).
///
/// Arrivals rather than running totals: accumulating in the caller keeps this
/// to one pass over each table, and a month with nobody in it simply has no
/// bucket.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MooreBucket {
    /// Which milestone, as one of the ledger's metric tags.
    pub metric: String,
    /// The month, as `YYYY-MM`.
    pub month: String,
    /// How many people first reached the milestone that month.
    pub count: i64,
}

#[derive(Debug, Default, Clone, Serialize, Deserialize)]
pub struct MooreBucketsResponse {
    pub buckets: Vec<MooreBucket>,
}

/// The months a sign-up referral report covers, first and last inclusive
/// (`user.referrals.monthly`).
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct ReferralsRequest {
    pub first: crate::report_kit::month::Month,
    pub last: crate::report_kit::month::Month,
}

/// One tallied report per month of the requested range, in order, including
/// months with no sign-ups.
#[derive(Debug, Default, Clone, Serialize, Deserialize)]
pub struct ReferralsResponse {
    pub months: Vec<crate::referrals::report::MonthReport>,
}

/// Every Solar System Ambassadors roster, in the order they were loaded,
/// and every account on any of them, with when it reached each milestone
/// (`user.ssa.history`).
#[derive(Debug, Default, Clone, Serialize, Deserialize)]
pub struct SsaHistoryResponse {
    pub rosters: Vec<SsaRoster>,

    /// One per account and roster address it matched; an account matching
    /// two roster addresses appears once for each.
    pub accounts: Vec<SsaAccount>,
}

impl SsaHistoryResponse {
    /// The report's history: the rosters in load order, and the accounts,
    /// each dated by the day (UTC) of each timestamp, with what each
    /// contributed to affiliate projects, by its id (`contributions`, which
    /// the log service counts and the frontend names), and the registrations
    /// and attendance of the DNSL `webinars` (`user.ssa.webinars`), dated as
    /// orrery's adapter
    /// dates them: a registration or a join by its day in UTC, an
    /// occurrence or a session by the day stored with it, in its webinar's
    /// time zone.
    pub fn history(
        &self,
        contributions: &std::collections::HashMap<
            Ulid,
            Vec<crate::ssa_progress::report::Contribution>,
        >,
        webinars: &[SsaWebinar],
    ) -> Result<crate::ssa_progress::report::History, anyhow::Error> {
        use crate::ssa_progress::{
            dnsl::{Attendee, Dnsl, Occurrence, Registrant, Session, Webinar},
            report::{Account, History, Milestone, Reached, Roster},
        };

        let rosters = self
            .rosters
            .iter()
            .map(|roster| Ok(Roster::new(day(&roster.as_of)?, roster.addresses.clone())))
            .collect::<Result<Vec<_>, anyhow::Error>>()?;

        let accounts = self
            .accounts
            .iter()
            .map(|account| {
                let reached = Reached::of_account(
                    day(&account.joined)?,
                    &[
                        (
                            Milestone::FoundationsTraining,
                            maybe_day(&account.foundations_training)?,
                        ),
                        (
                            Milestone::FoundationsBadge,
                            maybe_day(&account.foundations_badge)?,
                        ),
                        (
                            Milestone::ChampionCertificate,
                            maybe_day(&account.champion_certificate)?,
                        ),
                        (Milestone::Ambassador, maybe_day(&account.ambassador)?),
                    ],
                );
                Ok((
                    account.address.clone(),
                    Account {
                        key: account.user_id.to_string(),
                        addresses: account.addresses.clone(),
                        reached,
                        contributions: contributions
                            .get(&account.user_id)
                            .cloned()
                            .unwrap_or_default(),
                    },
                ))
            })
            .collect::<Result<Vec<_>, anyhow::Error>>()?;

        let webinars = webinars
            .iter()
            .map(|webinar| {
                Ok(Webinar {
                    topic: webinar.topic.clone(),
                    occurrences: webinar
                        .occurrences
                        .iter()
                        .map(|occurrence| {
                            Ok(Occurrence {
                                id: occurrence.id.clone(),
                                day: day(&occurrence.day)?,
                            })
                        })
                        .collect::<Result<_, anyhow::Error>>()?,
                    registrants: webinar
                        .registrants
                        .iter()
                        .map(|registrant| {
                            Ok(Registrant {
                                id: registrant.id.clone(),
                                email: registrant.email.clone(),
                                registered: day(&registrant.registered)?,
                                occurrences: registrant.occurrences.clone(),
                            })
                        })
                        .collect::<Result<_, anyhow::Error>>()?,
                    sessions: webinar
                        .sessions
                        .iter()
                        .map(|session| {
                            Ok(Session {
                                day: day(&session.day)?,
                                attendees: session
                                    .attendees
                                    .iter()
                                    .map(|attendee| {
                                        Ok(Attendee {
                                            registrant: attendee.registrant.clone(),
                                            email: attendee.email.clone(),
                                            joined: day(&attendee.joined)?,
                                        })
                                    })
                                    .collect::<Result<_, anyhow::Error>>()?,
                            })
                        })
                        .collect::<Result<_, anyhow::Error>>()?,
                })
            })
            .collect::<Result<Vec<_>, anyhow::Error>>()?;

        Ok(History::new(rosters, accounts).with_dnsl(Dnsl::new(webinars)))
    }

    /// The rosters as the upload page lists them, in load order.
    pub fn loaded(&self) -> Result<Vec<crate::ssa_progress::upload::Loaded>, anyhow::Error> {
        self.rosters
            .iter()
            .map(|roster| {
                Ok(crate::ssa_progress::upload::Loaded {
                    as_of: day(&roster.as_of)?,
                    size: roster.addresses.len(),
                    uploaded: day(&roster.uploaded)?,
                    by: roster.uploaded_by.clone(),
                    source: roster.source.clone(),
                })
            })
            .collect()
    }
}

/// The day of `when`, a date or a timestamp in UTC, as the SSA report counts
/// it.
fn day(when: &str) -> Result<crate::report_kit::day::Day, anyhow::Error> {
    crate::report_kit::day::Day::parse(when)
        .ok_or_else(|| anyhow::anyhow!("{when:?} is not a date the SSA report can read"))
}

fn maybe_day(when: &Option<String>) -> Result<Option<crate::report_kit::day::Day>, anyhow::Error> {
    when.as_deref().map(day).transpose()
}

/// One of NASA's Solar System Ambassadors rosters.
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SsaRoster {
    /// `YYYY-MM-DD`: the day NASA's list describes.
    pub as_of: String,
    /// When it was loaded, a timestamp in UTC.
    pub uploaded: String,
    /// Who loaded it, for a roster loaded in hydra; a roster copied from
    /// orrery names nobody.
    pub uploaded_by: Option<String>,
    /// The name of the file it was read from.
    pub source: String,
    /// Trimmed and in lower case.
    pub addresses: Vec<String>,
}

/// An account whose address is on a Solar System Ambassadors roster, and
/// when it reached each milestone: timestamps in UTC, of which the report
/// counts the day.
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SsaAccount {
    /// The account. Defaulted for a reply from a user service that predates
    /// it, under which every account would share the nil id.
    #[serde(default)]
    pub user_id: Ulid,

    /// The roster address the account matched, in lower case.
    pub address: String,
    /// Every address the account holds, which DNSL registrations are
    /// matched against as well as the roster address. Defaulted for a reply
    /// from a user service that predates it.
    #[serde(default)]
    pub addresses: Vec<String>,
    /// When the account was made.
    pub joined: String,
    pub foundations_training: Option<String>,
    pub foundations_badge: Option<String>,
    pub champion_certificate: Option<String>,
    pub ambassador: Option<String>,
}

/// A page of the Do NASA Science LIVE webinars the user service's copy of
/// the Zoom account holds (`user.ssa.webinars`), from the part at `start`.
///
/// The webinars are history that only grows, and one recurring webinar
/// gathers registrants without end, so no one message could hold them for
/// long: they are sent as a sequence of [`SsaWebinarPart`]s, a page of at
/// most [`SSA_WEBINAR_PAGE`] at a time, and put back together by
/// [`SsaWebinar::assemble`].
#[derive(Debug, Default, Clone, Copy, Serialize, Deserialize)]
pub struct SsaWebinarsRequest {
    pub start: usize,
}

/// The most parts a page of webinars holds. The largest part, a registrant
/// for a few dozen occurrences, is under a kilobyte.
pub const SSA_WEBINAR_PAGE: usize = 500;

/// One page of the webinars' parts.
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SsaWebinarsPage {
    /// Which state of the copy the page was read from. The copy changes as
    /// orrery's imports arrive, so pages of different versions don't belong
    /// together, and a reader that sees the version change starts again.
    pub version: i64,
    /// When the Zoom account was last imported, a timestamp in UTC; `None`
    /// if it never has been.
    pub zoom_imported: Option<String>,
    pub parts: Vec<SsaWebinarPart>,
    /// Where the next page starts, if there is one.
    pub next: Option<usize>,
}

impl SsaWebinarsPage {
    /// The page of `parts` (all of them, in order) from `start`.
    pub fn of(
        version: i64,
        zoom_imported: Option<String>,
        mut parts: Vec<SsaWebinarPart>,
        start: usize,
    ) -> SsaWebinarsPage {
        let end = start.saturating_add(SSA_WEBINAR_PAGE).min(parts.len());
        let next = (end < parts.len()).then_some(end);
        let parts = if start < end {
            parts.truncate(end);
            parts.split_off(start)
        } else {
            Vec::new()
        };
        SsaWebinarsPage {
            version,
            zoom_imported,
            parts,
            next,
        }
    }
}

/// A piece of the webinars, in the order [`SsaWebinar::parts`] gives them:
/// each webinar, then its occurrences and registrants, then each session
/// followed by its attendees. A piece belongs to the webinar, or the
/// session, last before it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum SsaWebinarPart {
    Webinar { topic: String },
    Occurrence(SsaOccurrence),
    Registrant(SsaRegistrant),
    Session { day: String },
    Attendee(SsaAttendee),
}

/// What an import from Zoom read (`user.ssa.zoom_import`, asked with
/// nothing), in a sentence or two for staff.
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SsaZoomImported {
    pub summary: String,
}

/// A webinar on SciStarter's Zoom account, as the user service's copy holds
/// it, for the SSA report's DNSL figures
/// (`common::ssa_progress::dnsl::Webinar`).
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SsaWebinar {
    pub topic: String,
    pub occurrences: Vec<SsaOccurrence>,
    pub registrants: Vec<SsaRegistrant>,
    pub sessions: Vec<SsaSession>,
}

impl SsaWebinar {
    /// `webinars` as the sequence of parts they're sent as.
    pub fn parts(webinars: &[SsaWebinar]) -> Vec<SsaWebinarPart> {
        let mut parts = Vec::new();
        for webinar in webinars {
            parts.push(SsaWebinarPart::Webinar {
                topic: webinar.topic.clone(),
            });
            parts.extend(
                webinar
                    .occurrences
                    .iter()
                    .cloned()
                    .map(SsaWebinarPart::Occurrence),
            );
            parts.extend(
                webinar
                    .registrants
                    .iter()
                    .cloned()
                    .map(SsaWebinarPart::Registrant),
            );
            for session in &webinar.sessions {
                parts.push(SsaWebinarPart::Session {
                    day: session.day.clone(),
                });
                parts.extend(
                    session
                        .attendees
                        .iter()
                        .cloned()
                        .map(SsaWebinarPart::Attendee),
                );
            }
        }
        parts
    }

    /// The webinars `parts` make up, every page's in order; refused when a
    /// piece comes before what it belongs to.
    pub fn assemble(
        parts: impl IntoIterator<Item = SsaWebinarPart>,
    ) -> Result<Vec<SsaWebinar>, anyhow::Error> {
        let mut webinars: Vec<SsaWebinar> = Vec::new();
        for part in parts {
            if let SsaWebinarPart::Webinar { topic } = part {
                webinars.push(SsaWebinar {
                    topic,
                    ..SsaWebinar::default()
                });
                continue;
            }
            let webinar = webinars
                .last_mut()
                .ok_or_else(|| anyhow::anyhow!("a webinar's part came before any webinar"))?;
            match part {
                SsaWebinarPart::Webinar { .. } => unreachable!("handled above"),
                SsaWebinarPart::Occurrence(occurrence) => webinar.occurrences.push(occurrence),
                SsaWebinarPart::Registrant(registrant) => webinar.registrants.push(registrant),
                SsaWebinarPart::Session { day } => webinar.sessions.push(SsaSession {
                    day,
                    attendees: Vec::new(),
                }),
                SsaWebinarPart::Attendee(attendee) => webinar
                    .sessions
                    .last_mut()
                    .ok_or_else(|| {
                        anyhow::anyhow!(
                            "webinar {:?}'s attendee came before any session",
                            webinar.topic
                        )
                    })?
                    .attendees
                    .push(attendee),
            }
        }
        Ok(webinars)
    }
}

/// One scheduled time of a webinar.
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SsaOccurrence {
    /// Zoom's id for it, which registrations name; blank for a webinar that
    /// happens once.
    pub id: String,
    /// `YYYY-MM-DD`, in the webinar's time zone.
    pub day: String,
}

/// Someone registered for a webinar.
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SsaRegistrant {
    /// Zoom's id for the registration, which attendance names.
    pub id: String,
    pub email: String,
    /// When they registered, a timestamp in UTC.
    pub registered: String,
    /// The [`SsaOccurrence::id`]s they registered for; none means all.
    pub occurrences: Vec<String>,
}

/// A time a webinar was held.
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SsaSession {
    /// `YYYY-MM-DD`, in the webinar's time zone.
    pub day: String,
    pub attendees: Vec<SsaAttendee>,
}

/// One join of a session.
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SsaAttendee {
    /// The [`SsaRegistrant::id`] Zoom ties them to; blank when none.
    pub registrant: String,
    /// The address they joined with, which may be blank.
    pub email: String,
    /// When they joined, a timestamp in UTC.
    pub joined: String,
}

/// A roster for hydra to keep, confirmed by the staff member who loaded it
/// (`user.ssa.load_roster`). Answered with nothing once it is stored.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SsaRosterLoad {
    /// `YYYY-MM-DD`.
    pub as_of: String,
    /// The name of the file it was read from.
    pub source: String,
    /// Trimmed, in lower case, each once.
    pub addresses: Vec<String>,
    pub uploaded_by: Ulid,
}

/// Every Foundations completion, by month and whether the account came
/// through EvolveMe, oldest first (`user.foundations.monthly`). The whole
/// history, since the report's running total needs it; one row per month.
#[derive(Debug, Default, Clone, Serialize, Deserialize)]
pub struct FoundationsCompletionsResponse {
    pub counts: Vec<crate::foundations::report::MonthCount>,
}

/// One library in the network directory (`user.library.directory_record` to
/// add, `user.library.directory_list` to read).
#[derive(Debug, Default, Clone, Serialize, Deserialize)]
pub struct LibraryDirectoryEntry {
    pub name: String,
    pub address: String,
    pub city: String,
    pub state: String,
    pub zipcode: String,
    pub org_type: String,
    pub url: String,
    /// The library's location as a GeoJSON `Point`, or empty when the address
    /// could not be resolved. A directory row without one is still a library;
    /// it just cannot be mapped.
    pub point: String,
    /// Empty on the way in; stamped by the service.
    pub recorded: String,
}

/// The result of adding one directory entry.
#[derive(Debug, Default, Clone, Serialize, Deserialize)]
pub struct LibraryDirectoryRecordResponse {
    /// False when a library of that name was already in the directory, so the
    /// entry was left alone. The import reports these as "already known"
    /// rather than as failures.
    pub added: bool,
}

/// An application to host an Acts of Science Connected event
/// (`user.acts_connected.record` to store, `user.acts_connected.list` to read
/// them all back).
///
/// One struct serves both directions: the form fills in everything but
/// `signup_id` and `recorded`, which the service stamps, and the staff export
/// reads the whole thing back. A separate "stored" type would be the same
/// fields twice.
#[derive(Debug, Default, Clone, Serialize, Deserialize)]
pub struct ActsConnectedSignup {
    /// Empty on the way in; filled in by the service.
    pub signup_id: String,
    /// Empty on the way in; stamped by the service.
    pub recorded: String,

    pub library_name: String,
    pub address1: String,
    pub address2: String,
    pub city: String,
    pub state: String,
    pub zip: String,
    pub country: String,

    pub contact_first: String,
    pub contact_last: String,
    pub contact_email: String,
    pub contact_phone: String,

    pub service_area: String,
    pub seating_capacity: String,
    pub tech_support: String,

    /// Which of the offered date-and-time slots the applicant can host, as
    /// free text — the form lets people qualify an answer, and staff read that
    /// text when scheduling.
    pub event1aft: String,
    pub event1eve: String,
    pub event2aft: String,
    pub event2eve: String,
    pub event3aft: String,
    pub event3mid: String,
    pub event3eve: String,
    pub event4aft: String,
    pub event4eve: String,
    pub event5aft: String,
    pub event5eve: String,
    pub eventpromote: String,

    pub additional_programming: String,
    pub why_interested: String,
    pub requirements: String,
    pub wired_ethernet: String,
    pub available_devices: String,
    pub comments: String,
    pub request_grant: String,
}

/// A stage of the Ambassador funnel.
///
/// Derived from the milestones a person has reached rather than stored: see
/// [`AmbassadorStage::derive`]. There is no `Initial` variant, because "has
/// reached no stage" is the absence of a stage — [`AmbassadorStage::derive`]
/// returns `None` for it, and no funnel export has a row to show.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum AmbassadorStage {
    /// Champion training finished.
    Tutorial,
    Application,
    Verified,
    /// An Ambassador: in the public directory.
    Passed,
    International,
    Rejected,
    Failed,
}

/// The milestones an Ambassador funnel stage is derived from.
///
/// Each field is a fact recorded somewhere in its own right — a timestamp on
/// the progress row, a date or a verdict on the application, the directory
/// date on the user — so that the stage stays a view of them and cannot
/// contradict them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AmbassadorMilestones {
    /// `ambassador_progress.tutorial_completed_at` is set.
    pub tutorial_completed: bool,
    /// A non-draft application with a `submitted` date exists.
    pub application_submitted: bool,
    /// The application carries a `verified` date.
    pub verified: bool,
    /// `users.ambassador` is set: the person is in the public directory.
    pub in_directory: bool,
    pub app_status: AmbassadorAppStatus,
    pub screening_status: AmbassadorScreeningStatus,
}

impl AmbassadorStage {
    /// The stage these milestones add up to, or `None` for somebody who has
    /// not started.
    ///
    /// The precedence is orrery's `ambassador_application_pre_save`: the two
    /// levers first — demotion to Champion, then promotion to Ambassador — then
    /// the ways the route can close, then how far along the open route the
    /// person got. Staff's verdict on the application therefore wins over the
    /// milestones it supersedes — demoting an Ambassador makes them a Champion
    /// again on the strength of the verdict alone, without disturbing the dates
    /// that record how they got there.
    pub fn derive(milestones: &AmbassadorMilestones) -> Option<AmbassadorStage> {
        if milestones.app_status == AmbassadorAppStatus::Champion {
            // The demotion lever, and it reaches back to Champion from any
            // later stage. Somebody demoted before ever finishing the training
            // is nowhere in the funnel rather than a Champion.
            return milestones
                .tutorial_completed
                .then_some(AmbassadorStage::Tutorial);
        }

        if milestones.app_status == AmbassadorAppStatus::Ambassador {
            // The promotion lever, and orrery checks it before the ways the
            // route can close: staff promoting somebody is the most recent word
            // on them, and orrery does not make the promotion wait on screening.
            return Some(AmbassadorStage::Passed);
        }

        if let Some(closed) =
            AmbassadorStage::closed_by(milestones.app_status, milestones.screening_status)
        {
            return Some(closed);
        }

        if milestones.in_directory {
            Some(AmbassadorStage::Passed)
        } else if milestones.verified {
            Some(AmbassadorStage::Verified)
        } else if milestones.application_submitted {
            Some(AmbassadorStage::Application)
        } else if milestones.tutorial_completed {
            Some(AmbassadorStage::Tutorial)
        } else {
            None
        }
    }

    /// The stage at which a verdict closes the route past Champion, if it
    /// closes it at all.
    ///
    /// Separate from [`AmbassadorStage::derive`], which calls it, because the
    /// caller recording that the route closed has to agree with the caller
    /// reporting where somebody stands about which verdicts close it.
    pub fn closed_by(
        app_status: AmbassadorAppStatus,
        screening_status: AmbassadorScreeningStatus,
    ) -> Option<AmbassadorStage> {
        if app_status == AmbassadorAppStatus::Rejected {
            return Some(AmbassadorStage::Rejected);
        }

        match screening_status {
            AmbassadorScreeningStatus::International => Some(AmbassadorStage::International),
            AmbassadorScreeningStatus::Failed => Some(AmbassadorStage::Failed),
            _ => None,
        }
    }

    pub const ALL: &'static [AmbassadorStage] = &[
        AmbassadorStage::Tutorial,
        AmbassadorStage::Application,
        AmbassadorStage::Verified,
        AmbassadorStage::Passed,
        AmbassadorStage::International,
        AmbassadorStage::Rejected,
        AmbassadorStage::Failed,
    ];

    /// What staff call this stage.
    pub fn label(self) -> &'static str {
        match self {
            AmbassadorStage::Tutorial => "Champion training complete",
            AmbassadorStage::Application => "Application submitted",
            AmbassadorStage::Verified => "Application verified",
            AmbassadorStage::Passed => "Ambassador",
            AmbassadorStage::International => "International",
            AmbassadorStage::Rejected => "Rejected",
            AmbassadorStage::Failed => "Screening failed",
        }
    }
}

/// Which stages of the Ambassador funnel to export (`user.ambassador.stages`).
///
/// The five staff funnel exports — one per stage, plus the Champions list that
/// spans three — are the same question asked of different stages, so they share
/// one request rather than one endpoint each.
#[derive(Debug, Default, Clone, Serialize, Deserialize)]
pub struct AmbassadorStagesRequest {
    /// The stages to include. An empty list matches nothing, so a caller
    /// cannot accidentally export everyone.
    pub stages: Vec<AmbassadorStage>,
}

/// One person at one stage of the Ambassador funnel.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AmbassadorStageRow {
    pub first_name: String,
    pub last_name: String,
    pub handle: String,
    pub email: String,
    pub stage: AmbassadorStage,
    /// The date the person reached that stage, as `YYYY-MM-DD`, or empty when
    /// the milestone it is derived from carries no date.
    pub since: String,
}

/// Where the accounts holding some addresses stand in the Ambassador funnel
/// (`user.ambassador.standings`).
///
/// Backs the staff page that finds the Champions and Ambassadors among an
/// event's Zoom registrants: the addresses are the ones registrants gave Zoom.
#[derive(Debug, Default, Clone, Serialize, Deserialize)]
pub struct AmbassadorStandingsRequest {
    /// Addresses to look up. Matched regardless of case, against any of an
    /// account's addresses, as sign-in matches them.
    pub addresses: Vec<String>,
}

/// The funnel standing of the account holding one of the requested
/// addresses. Addresses whose account is at no stage, or is a test account,
/// or that belong to no account at all, have none.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AmbassadorStanding {
    /// The address as it was requested.
    pub address: String,
    pub person: AmbassadorStageRow,
}

/// One row of the staff CSV export (`user.ambassador.export`). Wider than the
/// grid row: it carries the applicant's long-form answers too, matching what
/// orrery's export produces.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AmbassadorExportRow {
    pub user_ulid: String,
    pub username: String,
    pub first_name: String,
    pub last_name: String,
    pub handle: String,
    pub email: String,
    pub in_directory: bool,
    pub submitted: Option<String>,
    pub updated_at: String,
    pub draft: bool,
    pub hidden: bool,
    pub marked: bool,
    pub archived: bool,
    pub cohort: i64,
    pub app_status: String,
    pub screening_status: String,
    pub verified: Option<String>,
    pub orientation: Option<String>,
    pub kit_sent: Option<String>,
    pub renewal_date: Option<String>,
    pub birthdate: Option<String>,
    pub welcome_sent: bool,
    pub rejection_sent: bool,
    pub survey: bool,
    pub citscimonth: bool,
    pub background_check: bool,
    pub conduct: bool,
    pub phone: String,
    pub city: String,
    pub state: String,
    pub tee_size: String,
    pub gender: String,
    pub ethnicity: String,
    pub self_description: String,
    pub handles: String,
    pub introduction: String,
    pub introduction_other: String,
    pub experience: String,
    pub motivation: String,
    pub related: String,
    pub vision: String,
    pub activities: String,
    pub community_access: String,
    pub signature_name: String,
    pub signature_date: Option<String>,
    pub questions: String,
    pub bio: String,
    pub notes: String,
    pub reviewers: String,
    pub youtube_video_url: String,
}

/// Query for the public ambassador directory (`user.ambassador.directory`).
/// `name` matches a first or last name, the whole name either way round, or
/// the bio; `near` is "City, ST" for an exact place, an all-capitals state
/// code, or otherwise any part of a city, state or ZIP.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct AmbassadorDirectoryQuery {
    pub name: String,
    pub near: String,
    pub page: i64,
    pub order: AmbassadorDirectoryOrder,
}

/// How the public directory is sorted.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum AmbassadorDirectoryOrder {
    /// A shuffle that holds still: each application draws a random position
    /// once, so nobody is permanently at the top of an alphabetical list and
    /// paging does not repeat or skip anyone.
    #[default]
    Random,
    Name,
    /// Most recently certified first.
    Time,
}

impl AmbassadorDirectoryOrder {
    /// The `order` query-string value, or `None` for the default.
    pub fn as_param(self) -> Option<&'static str> {
        match self {
            AmbassadorDirectoryOrder::Random => None,
            AmbassadorDirectoryOrder::Name => Some("name"),
            AmbassadorDirectoryOrder::Time => Some("time"),
        }
    }

    /// Read an `order` query-string value; anything unrecognised is the default.
    pub fn from_param(param: &str) -> Self {
        match param {
            "name" => AmbassadorDirectoryOrder::Name,
            "time" => AmbassadorDirectoryOrder::Time,
            _ => AmbassadorDirectoryOrder::Random,
        }
    }
}

/// One card in the public ambassador directory.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AmbassadorDirectoryEntry {
    pub user_id: Ulid,
    pub name: String,
    pub city: String,
    pub state: String,
    pub image: Option<String>,
}

/// A page of the public ambassador directory.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AmbassadorDirectoryResponse {
    pub page: i64,
    pub pages: i64,
    pub total: i64,
    pub entries: Vec<AmbassadorDirectoryEntry>,
}

/// Request for one ambassador profile (`user.ambassador.profile`).
///
/// The viewer matters because a profile that is not listed publicly (not yet
/// promoted, demoted, or hidden) can still be previewed by its owner and by
/// staff, the way orrery lets them.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AmbassadorProfileQuery {
    pub user_id: Ulid,
    pub viewer: Option<Ulid>,
    pub viewer_is_staff: bool,
}

/// A single ambassador profile (`user.ambassador.profile`).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AmbassadorProfile {
    pub user_id: Ulid,
    pub name: String,
    pub first_name: String,
    pub image: Option<String>,
    pub city: String,
    pub state: String,
    /// Markdown written by the ambassador.
    pub bio: String,
    pub youtube_video_url: String,
    /// Whether the public directory lists this person. `false` only reaches
    /// the owner or staff, previewing.
    pub listed: bool,
    /// Events staff (or orrery, for an event's owner) linked to this person as
    /// an ambassador. The frontend owns the event data, so it narrows these to
    /// published ambassador events and adds the events the person manages.
    pub connected_event_ids: Vec<Ulid>,
    /// A few other listed ambassadors in the same state.
    pub nearby: Vec<AmbassadorDirectoryEntry>,
}

/// A logged-in visitor's message to a directory ambassador
/// (`user.ambassador.message_send`). Queued for staff moderation before it is
/// emailed to the ambassador. Mirrors orrery's `ambassador_send` args.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AmbassadorMessageForm {
    pub sender_id: Ulid,
    pub recipient_id: Ulid,
    pub first_name: String,
    pub last_name: String,
    pub subject: String,
    pub dates: String,
    pub body: String,
}

/// One queued contact message in the staff moderation grid
/// (`user.ambassador.message_list`).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AmbassadorMessageRow {
    pub id: Ulid,
    pub when: String,
    pub sender_id: Ulid,
    pub sender_email: String,
    pub recipient_id: Ulid,
    pub recipient_name: String,
    pub recipient_email: String,
    pub first_name: String,
    pub last_name: String,
    pub subject: String,
    pub dates: String,
    pub body: String,
    pub accepted: bool,
    pub sent: Option<String>,
}

/// Staff decision on a queued contact message
/// (`user.ambassador.message_review`). Accepting an un-sent message delivers it.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AmbassadorMessageReview {
    pub id: Ulid,
    pub accepted: bool,
}

/// Cohort label for display in the admin grid. Mirrors orrery's
/// `COHORT_CHOICES`: the special buckets 9998/9999 map to Hiatus/Withdrawn,
/// and every other id `n` displays as "Cohort {n + 1}".
pub fn ambassador_cohort_label(cohort: i64) -> String {
    match cohort {
        9998 => "Hiatus".to_string(),
        9999 => "Withdrawn".to_string(),
        n => format!("Cohort {}", n + 1),
    }
}

/// What kind of entity an `EntitySummary` describes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum EntitySummaryKind {
    Project,
    Event,
}

/// Lightweight description of a project or event used by dashboard
/// panels that present lists of entities (bookmarks, owned, joined,
/// recently visited).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EntitySummary {
    pub id: Ulid,
    pub kind: EntitySummaryKind,
    pub name: String,
    pub slug: String,
    pub image: Option<String>,
    pub status: String,
    pub created: String,
    /// Event start time (RFC 3339), if the entity is an event with a
    /// scheduled start. Always `None` for projects.
    #[serde(default)]
    pub begin: Option<String>,
    /// Event end time (RFC 3339), if scheduled. Always `None` for projects.
    #[serde(default)]
    pub end: Option<String>,
    /// The IANA name of the time zone of the event's venue, which its times
    /// are told in. `None` for projects, and for an event with no venue (one
    /// held online), whose times are told in the viewer's zone.
    #[serde(default)]
    pub zone: Option<String>,
}

impl EntitySummary {
    /// The canonical path of the entity's page, as the frontend's
    /// `entity_link` builds it, for a service that cannot reach that.
    pub fn page_path(&self) -> String {
        let prefix = match self.kind {
            EntitySummaryKind::Project => "projects",
            EntitySummaryKind::Event => "events",
        };

        format!("/{prefix}/{}", self.slug)
    }
}

/// A project's or an event's message box, for telling whoever reads it that
/// a message has arrived. `frontend.entity.mailbox` answers with it, given the
/// project's or event's id, or with `None` for any other id.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EntityMailbox {
    pub name: String,

    /// The path of the box's pages. A conversation is at this, a slash and
    /// the conversation's id.
    pub path: String,

    /// Who is told of a message.
    pub recipients: Vec<EmailRecipient>,
}

/// A user-saved point-of-interest. Returned by
/// `user.places.list_by_user`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UserPlace {
    pub id: Ulid,
    pub name: String,
    pub latitude: f64,
    pub longitude: f64,
    pub created: String,
}

/// Sent via `user.places.add`. The handler mints a new `id` and
/// inserts the row.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UserPlaceAdd {
    pub user_id: Ulid,
    pub name: String,
    pub latitude: f64,
    pub longitude: f64,
}

/// Sent via `user.places.delete`. The handler verifies that the place
/// belongs to `user_id` before deleting.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UserPlaceDelete {
    pub user_id: Ulid,
    pub id: Ulid,
}

/// The longest label a Link Token may have, as orrery's `LinkToken.name`.
pub const LINK_TOKEN_LABEL_LENGTH: usize = 64;

/// The label a Link Token gets when it is made without one, as on orrery.
pub const DEFAULT_LINK_TOKEN_LABEL: &str = "default";

/// A Link Token: a string an account holder gives an affiliate project, which
/// the project sends back with each contribution it reports, to say whose it
/// is. Returned by `user.link_tokens.ensure_by_user`, oldest first, which gives
/// an account with no token its first.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LinkToken {
    pub token: String,
    pub label: String,
    pub created: String,

    /// Copied from orrery, which keeps it until cutover: affiliates report
    /// to orrery until then, so deleting it here would disconnect nothing,
    /// and it is deleted there. See `common::primary::CopyKeeper`.
    pub orrery_owns: bool,
}

/// Sent via `user.link_tokens.add`. The handler mints a new token for
/// `user_id` and answers with a `LinkTokenAdded`. `label` is as the account
/// holder typed it.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LinkTokenAdd {
    pub user_id: Ulid,
    pub label: String,
}

/// The answer to `user.link_tokens.add`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum LinkTokenAdded {
    Added(LinkToken),

    /// The account already has a token with this label.
    LabelTaken(String),

    /// The label is longer than `LINK_TOKEN_LABEL_LENGTH`.
    LabelTooLong,
}

/// Sent via `user.link_tokens.delete`. Deletes the token only if it belongs
/// to `user_id`, and isn't one orrery keeps.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LinkTokenDelete {
    pub user_id: Ulid,
    pub token: String,
}

/// Self-applicable update for an ambassador application. Sent via
/// `user.ambassador.update`. The handler upserts on `user_id`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AmbassadorApplicationUpdate {
    pub user_id: Ulid,
    pub bio: String,
    pub city: String,
    pub state: String,
    pub contact_email: String,
    pub youtube_video_url: String,
}

/// Full ambassador application write, sent via `user.ambassador.save_draft`
/// (lax, `draft = true`) and `user.ambassador.submit` (final, `draft = false`,
/// stamps `submitted` and fires the application-submitted email + tag). Mirrors
/// orrery's `_write_ambassador_application_fields` + `_write_ambassador_user_fields`:
/// the applicant fields land on the application row, and the identity/address
/// fields (`first_name`..`birthdate`) land on the user record. Multi-selects
/// (`gender`/`ethnicity`/`activities`) are comma-joined by the caller.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AmbassadorApplicationForm {
    pub user_id: Ulid,
    // Application fields
    pub phone: String,
    pub city: String,
    pub state: String,
    pub tee_size: String,
    pub self_description: String,
    pub contact_email: String,
    pub handles: String,
    pub experience: String,
    pub motivation: String,
    pub related: String,
    pub vision: String,
    pub community_access: String,
    pub introduction: String,
    pub introduction_other: String,
    pub questions: String,
    pub signature_name: String,
    pub gender: String,
    pub ethnicity: String,
    pub activities: String,
    pub citscimonth: bool,
    pub background_check: bool,
    pub conduct: bool,
    pub birthdate: Option<String>,
    pub signature_date: Option<String>,
    // User-record fields
    pub first_name: String,
    pub last_name: String,
    pub address1: String,
    pub address2: String,
    pub zip: String,
}

/// A Take Action project logged by a Girl Scout troop at `/girlscouts-action`,
/// the last step of the Think Like a Citizen Scientist Journey. Sent via
/// `user.girlscouts.take_action_submit`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TakeActionSubmission {
    /// The signed-in submitter. Orrery accepted these anonymously and stored
    /// no timestamp, which left staff with write-ups they could not follow up
    /// on; the submitter is required here and the handler stamps the time.
    pub user_id: Ulid,
    pub troop: String,
    pub problem: String,
    pub solution: String,
    pub sustainable: String,
    /// URL of the troop photo, empty when none was attached.
    pub photo: String,
}

/// One Take Action submission as staff read it, with the submitter resolved.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TakeActionRow {
    pub submission_id: Ulid,
    pub user_id: Ulid,
    pub submitted: String,
    // Read-only submitter identity, joined from the user record
    pub name: String,
    pub handle: String,
    pub email: String,
    pub troop: String,
    pub problem: String,
    pub solution: String,
    pub sustainable: String,
    pub photo: String,
}

/// One page of the Take Action queue, requested via
/// `user.girlscouts.take_action_list`. Submissions accumulate indefinitely, so
/// the queue is paged rather than returned whole.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TakeActionListQuery {
    pub offset: i64,
    pub limit: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TakeActionList {
    pub rows: Vec<TakeActionRow>,
    /// Total across every page, for the pager.
    pub total: i64,
}

/// Filters for the staff Library Network browser, mirroring orrery's
/// `/staff/libraries`. Applied in SQL by user-service so the grid pages rather
/// than shipping every signup.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct LibrarySignupFilters {
    pub add_to_map: TriState,
    pub have_account: Vec<i64>,

    pub recorded_from: String,
    pub recorded_to: String,

    /// Matched across organization name, contact name and email at once.
    pub search: String,
    pub organization_name: String,
    pub organization_type: String,
    pub primary_job_type: String,
    pub organization_city: String,
    pub organization_state: String,
    pub organization_zip_code: String,
    pub organization_country: String,
    pub organization_web_page: String,
    pub email: String,
    pub job_title: String,
}

/// Request for `user.library.list`: which signups, and which page.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct LibrarySignupListRequest {
    pub filters: LibrarySignupFilters,
    /// 1-based. Zero or absent means the first page.
    pub page: i64,
    /// Zero means "every match, unpaged" — used by the CSV export.
    pub per_page: i64,
}

/// One Library Network signup, as the staff grid and CSV export show it.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LibrarySignupRow {
    pub signup_id: String,
    /// The row's id in orrery, while orrery still owns the sign-up form.
    /// Absent for signups created here.
    pub orrery_id: Option<i64>,
    pub recorded: String,
    pub user_ulid: String,
    pub email: String,
    pub first_name: String,
    pub last_name: String,
    pub job_title: String,
    pub have_account: String,
    pub organization_name: String,
    pub organization_type: String,
    pub primary_job_type: String,
    pub organization_street_address: String,
    pub organization_city: String,
    pub organization_state: String,
    pub organization_zip_code: String,
    pub organization_country: String,
    pub organization_web_page: String,
    pub organization_social_handles: String,
    pub add_to_map: bool,
}

/// Response for `user.library.list`: one page plus the total it came from.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LibrarySignupListResponse {
    pub rows: Vec<LibrarySignupRow>,
    pub total: i64,
}

/// One row of the "Prepare Map" export (`user.library.map`): the columns a
/// mapping tool wants, one per distinct organization.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LibraryMapRow {
    pub organization_name: String,
    pub organization_street_address: String,
    pub organization_city: String,
    pub organization_state: String,
    pub organization_zip_code: String,
    pub organization_country: String,
    pub organization_web_page: String,
}

/// A staff edit of a Library Network signup (`user.library.save`), or a new
/// signup from the public form (`user.library.create`). Every field the form
/// collects is present; identity and provenance columns are not editable.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct LibrarySignupUpdate {
    /// Empty when creating.
    pub signup_id: String,
    /// Only set when creating, from the session.
    pub user_ulid: Option<String>,
    pub email: String,
    pub first_name: String,
    pub last_name: String,
    pub job_title: String,
    pub have_account: i64,
    pub organization_name: String,
    pub organization_type: String,
    pub primary_job_type: String,
    pub organization_street_address: String,
    pub organization_city: String,
    pub organization_state: String,
    pub organization_zip_code: String,
    pub organization_country: String,
    pub organization_web_page: String,
    pub organization_social_handles: String,
    pub add_to_map: bool,
}

#[cfg(test)]
mod tests {
    use super::*;
    use assert2::check;

    #[test]
    fn an_ssa_history_dates_each_milestone_by_its_day_in_utc() {
        use crate::report_kit::day::Day;
        use crate::ssa_progress::report::{Contribution, Milestone, Project};

        let response = SsaHistoryResponse {
            rosters: vec![SsaRoster {
                as_of: "2025-12-01".to_string(),
                uploaded: "2025-12-01T17:30:14Z".to_string(),
                addresses: vec!["A@Example.invalid ".to_string()],
                ..SsaRoster::default()
            }],
            accounts: vec![
                SsaAccount {
                    user_id: Ulid::from_parts(1, 1),
                    address: "a@example.invalid".to_string(),
                    joined: "2025-11-02T23:59:59.5Z".to_string(),
                    champion_certificate: Some("2026-03-04T10:00:00Z".to_string()),
                    ..SsaAccount::default()
                },
                // A second account under the same address, and the
                // timestamp form orrery's copied columns take.
                SsaAccount {
                    user_id: Ulid::from_parts(1, 2),
                    address: "a@example.invalid".to_string(),
                    joined: "2025-10-01T00:00:00Z".to_string(),
                    ambassador: Some("2024-10-14 15:05:44.542087+00".to_string()),
                    ..SsaAccount::default()
                },
            ],
            ..SsaHistoryResponse::default()
        };

        let day = |year, month, day| Day::new(year, month, day).unwrap();
        let contributed = std::collections::HashMap::from([(
            Ulid::from_parts(1, 2),
            vec![Contribution {
                project: Project {
                    path: "/projects/clouds".to_string(),
                    name: "Clouds".to_string(),
                },
                day: day(2026, 3, 4),
                count: 3,
            }],
        )]);
        let progress = response
            .history(&contributed, &[])
            .unwrap()
            .as_of(day(2026, 3, 4));

        assert2::check!(progress.count(Milestone::Account) == 1);
        assert2::check!(progress.count(Milestone::ChampionCertificate) == 1);
        assert2::check!(progress.count(Milestone::Ambassador) == 1);
        assert2::check!(progress.count(Milestone::FoundationsBadge) == 0);

        assert2::check!(progress.participation.total == 3);

        let earlier = response
            .history(&contributed, &[])
            .unwrap()
            .as_of(day(2026, 3, 3));
        assert2::check!(earlier.count(Milestone::ChampionCertificate) == 0);
        assert2::check!(earlier.participation.total == 0);

        let loaded = response.loaded().unwrap();
        assert2::check!(loaded[0].as_of == day(2025, 12, 1));
        assert2::check!(loaded[0].size == 1);
    }

    /// An SSA who registered for and attended a DNSL under another of
    /// their account's addresses is counted, by the days orrery's adapter
    /// counts them by.
    #[test]
    fn an_ssa_history_counts_dnsl_registrations_under_any_account_address() {
        use crate::report_kit::day::Day;

        let response = SsaHistoryResponse {
            rosters: vec![SsaRoster {
                as_of: "2025-12-01".to_string(),
                uploaded: "2025-12-01T17:30:14Z".to_string(),
                addresses: vec!["ssa@example.invalid".to_string()],
                ..SsaRoster::default()
            }],
            accounts: vec![SsaAccount {
                user_id: Ulid::from_parts(1, 1),
                address: "ssa@example.invalid".to_string(),
                addresses: vec![
                    "ssa@example.invalid".to_string(),
                    "Home@Example.invalid".to_string(),
                ],
                joined: "2025-11-02T12:00:00Z".to_string(),
                ..SsaAccount::default()
            }],
            ..SsaHistoryResponse::default()
        };
        let webinars = [SsaWebinar {
            topic: "Do NASA Science LIVE: Comets".to_string(),
            occurrences: vec![SsaOccurrence {
                id: "1763600400000".to_string(),
                day: "2026-11-19".to_string(),
            }],
            registrants: vec![SsaRegistrant {
                id: "r1".to_string(),
                email: "home@example.invalid".to_string(),
                registered: "2026-11-01T23:30:00Z".to_string(),
                occurrences: vec!["1763600400000".to_string()],
            }],
            sessions: vec![SsaSession {
                day: "2026-11-19".to_string(),
                attendees: vec![SsaAttendee {
                    registrant: "r1".to_string(),
                    email: String::new(),
                    joined: "2026-11-20T01:05:00Z".to_string(),
                }],
            }],
        }];

        let day = |year, month, day| Day::new(year, month, day).unwrap();
        let history = response.history(&Default::default(), &webinars).unwrap();

        let before = history.as_of(day(2026, 10, 31));
        assert2::check!(before.dnsl.registered() == 0);

        let registered = history.as_of(day(2026, 11, 1));
        assert2::check!(registered.dnsl.registered() == 1);
        assert2::check!(registered.dnsl.attended() == 0);

        let attended = history.as_of(day(2026, 11, 20));
        assert2::check!(attended.dnsl.attended() == 1);
        assert2::check!(attended.dnsl.people[0].address == "ssa@example.invalid");
    }

    /// Two webinars, one with a session and its attendees.
    fn webinars() -> Vec<SsaWebinar> {
        let attendee = |registrant: &str| SsaAttendee {
            registrant: registrant.to_string(),
            email: String::new(),
            joined: "2026-11-20T01:00:00Z".to_string(),
        };
        vec![
            SsaWebinar {
                topic: "Do NASA Science LIVE".to_string(),
                occurrences: vec![SsaOccurrence {
                    id: String::new(),
                    day: "2026-11-19".to_string(),
                }],
                registrants: (0..3)
                    .map(|n| SsaRegistrant {
                        id: format!("r{n}"),
                        email: format!("{n}@example.invalid"),
                        registered: "2026-11-01T00:00:00Z".to_string(),
                        occurrences: Vec::new(),
                    })
                    .collect(),
                sessions: vec![
                    SsaSession {
                        day: "2026-11-18".to_string(),
                        attendees: Vec::new(),
                    },
                    SsaSession {
                        day: "2026-11-19".to_string(),
                        attendees: vec![attendee("r0"), attendee("r2")],
                    },
                ],
            },
            SsaWebinar {
                topic: "Do NASA Science LIVE: Save the Date".to_string(),
                ..SsaWebinar::default()
            },
        ]
    }

    #[test]
    fn webinars_sent_in_pages_of_parts_come_back_whole() {
        let webinars = webinars();
        let parts = SsaWebinar::parts(&webinars);
        check!(parts.len() == 1 + 1 + 3 + 1 + 1 + 2 + 1);

        // Page by page, as a reader asks, however the pages fall.
        let mut read = Vec::new();
        let mut start = Some(0);
        while let Some(at) = start {
            let page = SsaWebinarsPage::of(4, None, parts.clone(), at);
            check!(page.parts.len() <= SSA_WEBINAR_PAGE);
            read.extend(page.parts);
            start = page.next;
        }
        check!(SsaWebinar::assemble(read).unwrap() == webinars);

        // Split anywhere, even between a session and its attendees.
        for split in 0..=parts.len() {
            let (first, second) = parts.split_at(split);
            let rejoined = first.iter().chain(second).cloned();
            check!(SsaWebinar::assemble(rejoined).unwrap() == webinars);
        }
    }

    #[test]
    fn a_page_holds_at_most_its_share_and_says_where_the_next_starts() {
        let parts: Vec<SsaWebinarPart> = std::iter::once(SsaWebinarPart::Webinar {
            topic: "Do NASA Science LIVE".to_string(),
        })
        .chain((0..SSA_WEBINAR_PAGE + 10).map(|n| {
            SsaWebinarPart::Registrant(SsaRegistrant {
                id: n.to_string(),
                ..SsaRegistrant::default()
            })
        }))
        .collect();

        let first = SsaWebinarsPage::of(1, None, parts.clone(), 0);
        check!(first.parts.len() == SSA_WEBINAR_PAGE);
        check!(first.next == Some(SSA_WEBINAR_PAGE));

        let last = SsaWebinarsPage::of(1, None, parts.clone(), SSA_WEBINAR_PAGE);
        check!(last.parts.len() == 11);
        check!(last.next == None);

        let past = SsaWebinarsPage::of(1, None, parts, 10_000);
        check!(past.parts.is_empty());
        check!(past.next == None);
    }

    #[test]
    fn parts_out_of_order_are_refused() {
        check!(
            SsaWebinar::assemble([SsaWebinarPart::Session {
                day: "2026-11-19".to_string()
            }])
            .is_err()
        );
        check!(
            SsaWebinar::assemble([
                SsaWebinarPart::Webinar {
                    topic: "Do NASA Science LIVE".to_string()
                },
                SsaWebinarPart::Attendee(SsaAttendee::default()),
            ])
            .is_err()
        );
    }

    #[test]
    fn an_ssa_history_refuses_a_timestamp_it_cannot_date() {
        let response = SsaHistoryResponse {
            accounts: vec![SsaAccount {
                address: "a@example.invalid".to_string(),
                joined: "yesterday".to_string(),
                ..SsaAccount::default()
            }],
            ..SsaHistoryResponse::default()
        };

        assert2::check!(response.history(&Default::default(), &[]).is_err());
    }

    /// Somebody who has reached nothing at all.
    fn nobody() -> AmbassadorMilestones {
        AmbassadorMilestones {
            tutorial_completed: false,
            application_submitted: false,
            verified: false,
            in_directory: false,
            app_status: AmbassadorAppStatus::UnderReview,
            screening_status: AmbassadorScreeningStatus::ToVerify,
        }
    }

    /// An Ambassador: every milestone along the open route reached.
    fn ambassador() -> AmbassadorMilestones {
        AmbassadorMilestones {
            tutorial_completed: true,
            application_submitted: true,
            verified: true,
            in_directory: true,
            app_status: AmbassadorAppStatus::Accepted,
            screening_status: AmbassadorScreeningStatus::Verified,
        }
    }

    #[test]
    fn no_milestone_is_no_stage() {
        assert_eq!(AmbassadorStage::derive(&nobody()), None);
    }

    /// The open route, walked one milestone at a time.
    #[test]
    fn each_milestone_advances_the_stage() {
        let mut person = nobody();
        assert_eq!(AmbassadorStage::derive(&person), None);

        person.tutorial_completed = true;
        assert_eq!(
            AmbassadorStage::derive(&person),
            Some(AmbassadorStage::Tutorial)
        );

        person.application_submitted = true;
        assert_eq!(
            AmbassadorStage::derive(&person),
            Some(AmbassadorStage::Application)
        );

        person.verified = true;
        assert_eq!(
            AmbassadorStage::derive(&person),
            Some(AmbassadorStage::Verified)
        );

        person.in_directory = true;
        assert_eq!(
            AmbassadorStage::derive(&person),
            Some(AmbassadorStage::Passed)
        );
    }

    /// Demotion is a verdict, not an erasure.
    ///
    /// Staff demote an Ambassador for a hiatus and promote them again on
    /// return, so the demotion has to read as Champion while the milestones
    /// that got them there stay exactly as they were.
    #[test]
    fn demotion_returns_an_ambassador_to_champion() {
        let mut person = ambassador();
        person.app_status = AmbassadorAppStatus::Champion;
        // The caller clears the directory date in the same edit; the verdict
        // has to hold even before it does.
        assert_eq!(
            AmbassadorStage::derive(&person),
            Some(AmbassadorStage::Tutorial)
        );

        person.app_status = AmbassadorAppStatus::Accepted;
        assert_eq!(
            AmbassadorStage::derive(&person),
            Some(AmbassadorStage::Passed),
            "promoting again should restore the stage the milestones support"
        );
    }

    /// A demotion cannot invent a Champion out of somebody who never trained.
    #[test]
    fn demoting_an_untrained_person_is_no_stage() {
        let mut person = nobody();
        person.app_status = AmbassadorAppStatus::Champion;
        assert_eq!(AmbassadorStage::derive(&person), None);
    }

    /// Each way the route can close outranks how far along it the person got.
    #[test]
    fn a_closed_route_outranks_progress_along_it() {
        for (person, expected) in [
            (
                AmbassadorMilestones {
                    app_status: AmbassadorAppStatus::Rejected,
                    ..ambassador()
                },
                AmbassadorStage::Rejected,
            ),
            (
                AmbassadorMilestones {
                    screening_status: AmbassadorScreeningStatus::International,
                    ..ambassador()
                },
                AmbassadorStage::International,
            ),
            (
                AmbassadorMilestones {
                    screening_status: AmbassadorScreeningStatus::Failed,
                    ..ambassador()
                },
                AmbassadorStage::Failed,
            ),
        ] {
            assert_eq!(AmbassadorStage::derive(&person), Some(expected));
        }
    }

    /// The promotion lever reaches past a closed route, and past screening.
    ///
    /// orrery promotes on the verdict alone — its `promote_to_ambassador` says
    /// in as many words that screening is a prerequisite staff are trusted to
    /// have checked, not one the code enforces — so a promoted Ambassador whose
    /// screening row still says otherwise is an Ambassador.
    #[test]
    fn promotion_outranks_a_closed_route() {
        let person = AmbassadorMilestones {
            app_status: AmbassadorAppStatus::Ambassador,
            screening_status: AmbassadorScreeningStatus::Failed,
            in_directory: false,
            ..ambassador()
        };

        assert_eq!(
            AmbassadorStage::derive(&person),
            Some(AmbassadorStage::Passed)
        );
    }

    /// ...but demotion outranks promotion, because it is its inverse and comes
    /// first in orrery's precedence.
    #[test]
    fn demotion_outranks_promotion() {
        let person = AmbassadorMilestones {
            app_status: AmbassadorAppStatus::Champion,
            ..ambassador()
        };

        assert_eq!(
            AmbassadorStage::derive(&person),
            Some(AmbassadorStage::Tutorial)
        );
    }

    /// Every value orrery can store has to decode to its own variant.
    ///
    /// An unlisted one decodes as `UnderReview`, which would read a serving
    /// Ambassador as an unexamined applicant — and did, for the 120 accounts
    /// carrying orrery's `AMBASSADOR` verdict before it had a variant here.
    #[test]
    fn every_app_status_orrery_writes_round_trips() {
        for status in AmbassadorAppStatus::all() {
            assert_eq!(
                AmbassadorAppStatus::from_i64(status.as_i64()),
                *status,
                "{status:?} does not survive the database"
            );
        }
    }

    /// Champion outranks a closed route, matching orrery's precedence: a
    /// demotion is staff's most recent word on the application.
    #[test]
    fn demotion_outranks_a_closed_screening() {
        let person = AmbassadorMilestones {
            app_status: AmbassadorAppStatus::Champion,
            screening_status: AmbassadorScreeningStatus::International,
            ..ambassador()
        };

        assert_eq!(
            AmbassadorStage::derive(&person),
            Some(AmbassadorStage::Tutorial)
        );
    }

    #[test]
    fn every_stage_is_reachable_and_labelled() {
        for stage in AmbassadorStage::ALL {
            assert!(!stage.label().is_empty());
        }
    }
}
