use std::collections::BTreeMap;
use std::sync::Arc;

use crate::badge::Badge;
use crate::service::TriggerEvent;
use crate::timestring::TimeString;
use anyhow::Error;
use serde_json::Value as JsonValue;
use ulid::Ulid;

#[derive(serde::Serialize, serde::Deserialize, Debug, Clone)]
pub struct Signup {
    pub handle: String,
    pub email: String,
    pub password: String,
    pub newsletter: bool,
    pub zipcode: String,
    pub protected: bool,
    pub point: Option<String>,
    pub tags: Vec<String>,
    pub disabled_password: bool,
    /// A badge staked out by the tracked go link the visitor arrived through
    /// (orrery's `grant-badge` session key). Carried on the signup rather than
    /// granted by the caller so that both lanes obey it: the immediate one,
    /// and the deferred one, where it waits on the pending row until the
    /// emailed link is clicked — possibly in another browser, where no session
    /// key survives.
    pub badgeclass: Option<crate::badge::Badge>,
    /// Where the visitor came from, recorded on the account it creates.
    /// Defaulted so that a service built before the field existed still
    /// decodes the message.
    #[serde(default)]
    pub attribution: Attribution,
    /// Training steps the visitor earned before having an account to record
    /// them on -- a tracked go link followed signed out, such as the one on
    /// the last page of the Foundations tutorial. Carried on the signup for
    /// the reason the badge is: every lane records them, and the deferred one
    /// keeps them on the pending row until the emailed link is clicked.
    #[serde(default)]
    pub pending_transitions: Vec<PendingTransition>,
}

/// A training step a visitor earned while signed out, waiting for the account
/// it will be recorded on: what a tracked go link leaves in the session of a
/// visitor who has no account yet. Orrery holds the same thing under its
/// session's `pending_transitions` key.
#[derive(serde::Serialize, serde::Deserialize, Debug, Clone, PartialEq, Eq)]
pub struct PendingTransition {
    pub workflow: WorkflowType,
    /// The step as the user service names it (see
    /// [`WorkflowType::canonical_step`]).
    pub step: String,
}

/// The visit that brought a new account's owner to the site: the referrer,
/// landing path (`origin`), and UTM tags of their first page load, captured
/// by the frontend's `FirstTouchMiddleware`. The fields are the `users`
/// columns of the same names, and mirror orrery's (`src/attribution.rs`
/// there), whose accounts the user sync copies here with them.
#[derive(serde::Serialize, serde::Deserialize, Debug, Clone, Default, PartialEq, Eq)]
pub struct Attribution {
    pub referer: String,
    pub origin: String,
    pub utm_source: String,
    pub utm_medium: String,
    pub utm_campaign: String,
    pub utm_term: String,
    pub utm_content: String,
}

#[derive(serde::Serialize, serde::Deserialize, Debug, Clone)]
pub struct Login {
    pub email: String,
    pub password: String,
}

/// A signup that Turnstile could not vouch for, to be deferred behind an
/// emailed completion link instead of being rejected. Payload for
/// `user.auth.defer_signup`.
#[derive(serde::Serialize, serde::Deserialize, Debug, Clone)]
pub struct DeferSignup {
    pub signup: Signup,
    /// Local path to resume once the account is created.
    pub next: Option<String>,
    /// Client IP, used to rate limit the deferred lane.
    pub ip_address: Option<String>,
}

#[derive(serde::Serialize, serde::Deserialize, Debug, Clone)]
pub enum DeferSignupOutcome {
    /// The completion email was sent, or one was already sent recently.
    Deferred,
    /// The address already belongs to an account; the visitor should log in.
    AlreadyRegistered,
    /// Too many deferred signups from this IP address in the last hour.
    RateLimited,
}

/// Payload for `user.auth.complete_signup`: redeem an emailed completion
/// code, creating the deferred account. The response is None when the code
/// is unknown or expired.
#[derive(serde::Serialize, serde::Deserialize, Debug, Clone)]
pub struct CompleteSignup {
    pub code: String,
}

#[derive(serde::Serialize, serde::Deserialize, Debug, Clone)]
pub struct CompleteSignupResponse {
    pub basic_info: BasicInfo,
    /// Local path to resume, captured when the signup was deferred.
    pub next: Option<String>,
}

/// Payload for `user.auth.resend_email_verification`: send the account's
/// confirmation email again, as the unconfirmed-email banner offers to, or
/// send one to another of its addresses, as the settings page offers to.
#[derive(serde::Serialize, serde::Deserialize, Debug, Clone)]
pub struct ResendEmailVerification {
    pub user_id: Ulid,

    /// The address to confirm, which must be one of the account's. None for
    /// the account's primary address.
    #[serde(default)]
    pub email: Option<String>,
}

/// What became of a request to send the confirmation email again, which
/// decides what the banner says next.
#[derive(serde::Serialize, serde::Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
pub enum EmailVerificationResend {
    /// A new confirmation email is on its way.
    Sent,
    /// One was sent less than a minute ago.
    TooSoon,
    /// As many were sent in the last day as one account may ask for.
    LimitReached,
    /// The address is on the do-not-send list -- it bounced, complained, or
    /// unsubscribed -- so no email we send would reach it.
    Undeliverable,
    /// The address named is not one of the account's, so nothing was sent.
    NotOnAccount,
}

/// Payload for `user.auth.verify_email`: redeem the code from a confirmation
/// email. The response is None when the code is unknown or expired.
#[derive(serde::Serialize, serde::Deserialize, Debug, Clone)]
pub struct VerifyEmail {
    pub code: String,
}

/// The address a confirmation code vouched for, and the account it is on.
#[derive(serde::Serialize, serde::Deserialize, Debug, Clone, PartialEq, Eq)]
pub struct VerifiedEmail {
    pub user_id: Ulid,
    pub email: String,
}

/// One of an account's email addresses, as its owner sees it.
#[derive(serde::Serialize, serde::Deserialize, Debug, Clone, PartialEq, Eq)]
pub struct AccountEmail {
    pub email: String,
    pub verified: bool,
    /// The address the account signed up with, which mail is sent to.
    pub primary: bool,
}

/// The response to `user.emails.account` (payload: the account's id): the
/// addresses on the account, primary first, and the ones its owner has asked
/// to add, which join it when the link mailed to them is followed.
#[derive(serde::Serialize, serde::Deserialize, Debug, Clone, Default, PartialEq, Eq)]
pub struct AccountEmails {
    pub addresses: Vec<AccountEmail>,
    pub pending: Vec<String>,
}

/// Payload for `user.emails.add_own`: add an address to the account at its
/// owner's asking. It joins the account at once, unconfirmed.
#[derive(serde::Serialize, serde::Deserialize, Debug, Clone)]
pub struct EmailAdd {
    pub user_id: Ulid,
    pub email: String,
}

/// What became of a request to add an address at once.
#[derive(serde::Serialize, serde::Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
pub enum EmailAdded {
    Added,
    /// That is not an address mail could be delivered to.
    Invalid,
    /// The account already has the address, in this or another spelling.
    AlreadyYours,
    /// Another account has the address, in this or another spelling.
    Taken,
}

/// Payload for `user.emails.request_add`: mail an address the link that adds
/// it to the account, so that it joins only once its owner shows they read
/// its mail.
#[derive(serde::Serialize, serde::Deserialize, Debug, Clone)]
pub struct EmailAddRequest {
    pub user_id: Ulid,
    pub email: String,
}

/// What became of a request to add an address.
#[derive(serde::Serialize, serde::Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
pub enum EmailAddRequested {
    /// The link that adds the address is on its way to it.
    Sent,
    /// That is not an address mail could be delivered to.
    Invalid,
    /// The account already has the address, in this or another spelling.
    AlreadyYours,
    /// Another account has the address.
    Taken,
    /// One was sent to the address less than a minute ago.
    TooSoon,
    /// As many were sent to the address in the last day as may be.
    LimitReached,
    /// The address is on the do-not-send list.
    Undeliverable,
}

/// Payload for `user.emails.drop`: take an address off the account, or stop
/// waiting for one to be confirmed.
#[derive(serde::Serialize, serde::Deserialize, Debug, Clone)]
pub struct EmailDrop {
    pub user_id: Ulid,
    pub email: String,
}

/// What became of a request to drop an address.
#[derive(serde::Serialize, serde::Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
pub enum EmailDropped {
    Dropped,
    /// The primary address stays, since mail goes to it.
    Primary,
    /// The account has no such address, and is waiting for none.
    NotFound,
}

/// Payload for `user.emails.bounced`: mail to this address has bounced, so it
/// no longer counts as confirmed.
#[derive(serde::Serialize, serde::Deserialize, Debug, Clone)]
pub struct BouncedEmail {
    pub email: String,
}

/// Profile fields returned to Science Near Me after a successful credential
/// check (the encrypted payload of the /api/login-for-snm bridge).
#[derive(serde::Serialize, serde::Deserialize, Debug, Clone)]
pub struct SnmProfile {
    /// The user's handle, or None when unset.
    pub username: Option<String>,
    pub first_name: String,
    pub last_name: String,
    /// All of the user's email addresses (primary first).
    pub emails: Vec<String>,
    /// The user's zip code, or None when unset.
    pub zip_code: Option<String>,
    pub newsletter: bool,
}

#[derive(serde::Serialize, serde::Deserialize, Debug, Clone)]
pub struct Session {
    pub session_id: String,
    pub expires: Option<String>,
    pub data: Box<[u8]>,
}

impl Session {
    pub fn new(
        session_id: impl Into<String>,
        expires: impl Into<Option<String>>,
        data: &BTreeMap<String, JsonValue>,
    ) -> Result<Session, Error> {
        Ok(Session {
            session_id: session_id.into(),
            expires: expires.into(),
            data: flexbuffers::to_vec(data)?.into_boxed_slice(),
        })
    }

    pub fn decode(&self) -> Result<BTreeMap<String, JsonValue>, Error> {
        Ok(flexbuffers::from_slice(&self.data)?)
    }

    pub fn encode(&mut self, data: BTreeMap<String, JsonValue>) -> Result<(), Error> {
        self.data = flexbuffers::to_vec(data)?.into_boxed_slice();
        Ok(())
    }
}

pub trait UserInfo {
    fn user_id(&self) -> Option<Ulid>;
    fn handle(&self) -> &str;
    fn is_staff(&self) -> bool;
    fn is_superuser(&self) -> bool;
    fn has_handle(&self) -> bool;

    /// Whether this is an agent account: one an AI assistant browses the
    /// site as, through a session the staff MCP tool `open_browser_session`
    /// opens. Such a session is read-only and leaves no analytics behind.
    fn is_agent(&self) -> bool;

    fn can_access_admin(&self) -> bool {
        self.is_staff() | self.is_superuser()
    }
}

pub struct Unauthenticated;

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct BasicInfo {
    pub user_id: Ulid,
    pub handle: String,
    pub is_staff: bool,
    pub is_superuser: bool,
    pub public: bool,
    pub protected: bool,
    pub needs_point: bool,
    /// See [UserInfo::is_agent]. Absent from a session stored before agent
    /// accounts existed, which can only belong to an ordinary account.
    #[serde(default)]
    pub is_agent: bool,
}

/// Which agent account an agent browsing session is opened as: the one with
/// staff privileges, or the one that is an ordinary member.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentView {
    Staff,
    Member,
}

impl AgentView {
    pub const ALL: [AgentView; 2] = [AgentView::Staff, AgentView::Member];

    pub fn name(self) -> &'static str {
        match self {
            AgentView::Staff => "staff",
            AgentView::Member => "member",
        }
    }

    pub fn from_name(name: &str) -> Option<AgentView> {
        AgentView::ALL.into_iter().find(|view| view.name() == name)
    }

    /// Whether the account for this view has staff privileges.
    pub fn is_staff(self) -> bool {
        matches!(self, AgentView::Staff)
    }
}

impl UserInfo for Unauthenticated {
    fn user_id(&self) -> Option<Ulid> {
        None
    }

    fn handle(&self) -> &str {
        "Unknown"
    }

    fn is_staff(&self) -> bool {
        false
    }

    fn is_superuser(&self) -> bool {
        false
    }

    fn has_handle(&self) -> bool {
        false
    }

    fn is_agent(&self) -> bool {
        false
    }
}

/// What a private user is called wherever their identity would otherwise
/// appear. Every surface that names a user to somebody else must render a
/// private user as this, never as their handle: handles are frequently
/// district usernames or real names.
pub const PRIVATE_DISPLAY_NAME: &str = "Private";

/// Why a protected user's message is refused, in the words shown to them.
/// Shared so the frontend can say it before the send and forum-service can
/// say it while refusing one that arrives anyway.
pub const PROTECTED_SENDER_REFUSAL: &str = "As a side effect of protecting your privacy, it is impossible for you to send messages via SciStarter.";

/// A tag name in the one form both codebases store, matching what orrery's
/// `Tags` does on the way into its column: stripped of surrounding whitespace
/// and of the `#` people write when they mean a hashtag, then lowercased.
///
/// Every path that writes a tag, and every rule that recognizes one, goes
/// through here. A tag stored in some other spelling would be a row orrery
/// could never have produced; a tag *matched* in some other spelling silently
/// fails to be the tag it plainly is, which is how `#girlscout` once arrived
/// on an account without protecting it.
///
/// Returns the empty string for anything that was only punctuation and space;
/// callers drop those rather than store a nameless tag.
pub fn normalize_tag(tag: &str) -> String {
    tag.trim().trim_matches('#').to_lowercase()
}

/// Signup-context tags (from a `?tag=` parameter, carried in the session)
/// that mark the account being created as one whose owner needs protection
/// — a cohort signing up through a partner that enrolls minors. Kept in
/// step with orrery's `PROTECTED_SIGNUP_TAGS`.
pub const PROTECTED_SIGNUP_TAGS: [&str; 4] =
    ["laplstudent", "girlscout", "port-charlotte", "dca-ca-gov"];

/// Whether an account signing up under `tags` must be protected.
///
/// Matched on the normalized name rather than the literal one: the tag reaches
/// us from URLs typed by partners, and only some of the paths it travels
/// lowercase it or drop a leading `#` on the way. What is at stake in a missed
/// match is a minor's account going unprotected, so this is generous about
/// spelling in the one direction that can only ever protect more people.
pub fn signup_needs_protection<S: AsRef<str>>(tags: &[S]) -> bool {
    tags.iter().any(|tag| {
        let tag = normalize_tag(tag.as_ref());

        PROTECTED_SIGNUP_TAGS.contains(&tag.as_str())
    })
}

/// A training a signup tag can credit its cohort with outright, badge and
/// all. The partner runs the training with its cohort before enrolling them,
/// so the grant records something that already happened off-site.
///
/// Which tags credit which training is data, not code: staff keep it in
/// orrery's admin (`core.SignupTagGrant`), user-service mirrors it into
/// `signup_tag_grants`, and staff may add rows of their own in hydra's admin.
/// Spelled as orrery's `SignupTagGrant.Badge`.
///
/// Kept apart from `PROTECTED_SIGNUP_TAGS` even though the cohorts overlap:
/// protecting an account and crediting it are separate decisions about the
/// same cohort, and a partner can need one without the other -- girlscout is
/// protected and is not credited, ldpl is credited and is not protected.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub enum SignupTagBadge {
    Foundations,
}

impl SignupTagBadge {
    pub const ALL: [SignupTagBadge; 1] = [SignupTagBadge::Foundations];

    /// The spelling stored in the database and sent by orrery.
    pub fn as_str(self) -> &'static str {
        match self {
            SignupTagBadge::Foundations => "foundations",
        }
    }

    pub fn parse(value: &str) -> Option<SignupTagBadge> {
        SignupTagBadge::ALL
            .into_iter()
            .find(|badge| badge.as_str() == value)
    }

    /// The badge the training awards.
    pub fn badge(self) -> Badge {
        match self {
            SignupTagBadge::Foundations => Badge::FoundationsOfCitizenScience,
        }
    }
}

/// The longest tag a signup tag grant may name, as orrery's
/// `SignupTagGrant.tag`.
pub const SIGNUP_TAG_GRANT_TAG_LENGTH: usize = 64;

/// The longest path a signup tag grant may send people on to, as orrery's
/// `SignupTagGrant.next_path`.
pub const SIGNUP_TAG_GRANT_NEXT_PATH_LENGTH: usize = 200;

/// One signup tag grant. Returned by `user.signup_tag_grants.list`, in tag
/// order.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct SignupTagGrant {
    pub id: i64,
    pub tag: String,
    pub badge: SignupTagBadge,

    /// Where the link handing out the tag sends people once they have signed
    /// up or signed in: a path on this site, or empty. Only the link carries
    /// it; the grant credits the tag however it arrives.
    pub next_path: String,

    pub created: String,

    /// Copied from orrery's admin, which keeps it until cutover, so it is
    /// deleted there; see `common::primary::CopyKeeper`.
    pub orrery_owns: bool,
}

/// Sent via `user.signup_tag_grants.add`. `tag` and `next_path` are as staff
/// typed them; the handler normalizes the tag, trims the path and answers
/// with a `SignupTagGrantAdded`.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct SignupTagGrantAdd {
    pub tag: String,
    pub badge: SignupTagBadge,
    pub next_path: String,
}

/// The answer to `user.signup_tag_grants.add`.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub enum SignupTagGrantAdded {
    Added(SignupTagGrant),

    /// The tag, normalized, already credits this badge.
    AlreadyGranted(String),

    /// Nothing is left of the tag once normalized.
    EmptyTag,

    /// The tag is longer than `SIGNUP_TAG_GRANT_TAG_LENGTH`.
    TagTooLong,

    /// The path to send people on to is not a path on this site; see
    /// `common::redirect::is_local_next`.
    NextPathNotLocal,

    /// The path is longer than `SIGNUP_TAG_GRANT_NEXT_PATH_LENGTH`.
    NextPathTooLong,
}

/// Sent via `user.signup_tag_grants.delete`. Deletes the grant only if it was
/// made here, not copied from orrery.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct SignupTagGrantDelete {
    pub id: i64,
}

/// Signup-context tags whose cohort is welcomed in its own words, and the
/// trigger that sends each one. Kept in step with orrery's
/// `User.WELCOME_TEMPLATES_BY_TAG`, including its order.
///
/// Order is the rule, not an accident: a Girl Scout volunteer carries the
/// `girlscout` tag as well, so the volunteer entry has to be reached first or
/// they would be welcomed as a Scout.
pub const WELCOME_TRIGGERS_BY_SIGNUP_TAG: [(&str, TriggerEvent); 2] = [
    (
        "girlscout-volunteer",
        TriggerEvent::UserWelcomeGirlScoutVolunteer,
    ),
    ("girlscout", TriggerEvent::UserWelcomeGirlScout),
];

/// The trigger that welcomes an account signing up under `tags`, or `None` for
/// the generic welcome.
///
/// The table names the [`TriggerEvent`] itself rather than the string it
/// serializes to: the two spellings of a trigger name are exactly the kind of
/// thing that drifts, and strum renders `UserWelcomeGirlScout` as
/// `user-welcome-girl-scout`, not as the tag it is named after.
///
/// Matched on the normalized name for the reason
/// [`signup_needs_protection`] is: the tag arrives from a URL a partner
/// typed, and `#GirlScout` is the same cohort as `girlscout`.
pub fn welcome_trigger_for_signup<S: AsRef<str>>(tags: &[S]) -> Option<TriggerEvent> {
    let names: Vec<String> = tags.iter().map(|tag| normalize_tag(tag.as_ref())).collect();

    WELCOME_TRIGGERS_BY_SIGNUP_TAG
        .iter()
        .find(|(tag, _)| names.iter().any(|name| name == tag))
        .map(|(_, trigger)| *trigger)
}

impl BasicInfo {
    pub fn is_private(&self) -> bool {
        !self.public || self.protected
    }

    pub fn display_handle(&self) -> &str {
        if self.is_private() {
            PRIVATE_DISPLAY_NAME
        } else if self.handle.trim().is_empty() {
            "Nemo" // Maybe this should just be "No Handle", "Nemo" is kind of quirky
        } else {
            &self.handle
        }
    }

    /// Whether this user may originate a message. A protected user may not:
    /// the message would name them to whoever receives it, which is the one
    /// thing their protection exists to prevent. Merely non-public users are
    /// unaffected — they chose a quiet profile, not anonymity.
    ///
    /// orrery allows protected users one exception, writing to the
    /// administrator or manager of an edtech group they belong to; hydra has
    /// no group membership to hang that exception on, so it refuses outright.
    pub fn may_send_messages(&self) -> bool {
        !self.protected
    }
}

impl UserInfo for BasicInfo {
    fn user_id(&self) -> Option<Ulid> {
        Some(self.user_id)
    }

    fn handle(&self) -> &str {
        self.handle.as_str()
    }

    fn is_staff(&self) -> bool {
        self.is_staff || self.is_superuser
    }

    fn is_superuser(&self) -> bool {
        self.is_superuser
    }

    fn has_handle(&self) -> bool {
        !self.handle.is_empty()
    }

    fn is_agent(&self) -> bool {
        self.is_agent
    }
}

impl UserInfo for Option<BasicInfo> {
    fn user_id(&self) -> Option<Ulid> {
        match self {
            Some(info) => info.user_id(),
            None => Unauthenticated.user_id(),
        }
    }

    fn handle(&self) -> &str {
        match self {
            Some(info) => info.handle(),
            None => Unauthenticated.handle(),
        }
    }

    fn is_staff(&self) -> bool {
        match self {
            Some(info) => info.is_staff(),
            None => Unauthenticated.is_staff(),
        }
    }

    fn is_superuser(&self) -> bool {
        match self {
            Some(info) => info.is_superuser(),
            None => Unauthenticated.is_superuser(),
        }
    }

    fn has_handle(&self) -> bool {
        match self {
            Some(info) => info.has_handle(),
            None => Unauthenticated.has_handle(),
        }
    }

    fn is_agent(&self) -> bool {
        match self {
            Some(info) => info.is_agent(),
            None => Unauthenticated.is_agent(),
        }
    }
}

impl UserInfo for Option<&BasicInfo> {
    fn user_id(&self) -> Option<Ulid> {
        match self {
            Some(info) => info.user_id(),
            None => Unauthenticated.user_id(),
        }
    }

    fn handle(&self) -> &str {
        match self {
            Some(info) => info.handle(),
            None => Unauthenticated.handle(),
        }
    }

    fn is_staff(&self) -> bool {
        match self {
            Some(info) => info.is_staff(),
            None => Unauthenticated.is_staff(),
        }
    }

    fn is_superuser(&self) -> bool {
        match self {
            Some(info) => info.is_superuser(),
            None => Unauthenticated.is_superuser(),
        }
    }

    fn has_handle(&self) -> bool {
        match self {
            Some(info) => info.has_handle(),
            None => Unauthenticated.has_handle(),
        }
    }

    fn is_agent(&self) -> bool {
        match self {
            Some(info) => info.is_agent(),
            None => Unauthenticated.is_agent(),
        }
    }
}

impl UserInfo for Option<Arc<BasicInfo>> {
    fn user_id(&self) -> Option<Ulid> {
        match self {
            Some(info) => info.user_id(),
            None => Unauthenticated.user_id(),
        }
    }

    fn handle(&self) -> &str {
        match self {
            Some(info) => info.handle(),
            None => Unauthenticated.handle(),
        }
    }

    fn is_staff(&self) -> bool {
        match self {
            Some(info) => info.is_staff(),
            None => Unauthenticated.is_staff(),
        }
    }

    fn is_superuser(&self) -> bool {
        match self {
            Some(info) => info.is_superuser(),
            None => Unauthenticated.is_superuser(),
        }
    }

    fn has_handle(&self) -> bool {
        match self {
            Some(info) => info.has_handle(),
            None => Unauthenticated.has_handle(),
        }
    }

    fn is_agent(&self) -> bool {
        match self {
            Some(info) => info.is_agent(),
            None => Unauthenticated.is_agent(),
        }
    }
}

pub trait UserDisplayStr {
    fn display_str(&self) -> String;
}

impl UserDisplayStr for Option<Arc<BasicInfo>> {
    fn display_str(&self) -> String {
        match self {
            Some(user) => user.user_id.to_string(),
            None => "anonymous".to_string(),
        }
    }
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct UserBadge {
    pub badge: Badge,
    pub when: TimeString, // Timestamp when badge was earned
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct UserAndBadge {
    pub user_id: Ulid,
    pub badge: Badge,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct BadgeHoldersRequest {
    pub badge: Badge,
    pub search: Option<String>,
    pub page: Option<u32>,
    pub limit: Option<u32>,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct BadgeHolderInfo {
    pub user_id: Ulid,
    pub handle: String,
    pub first_name: String,
    pub last_name: String,
    pub primary_email: String,
    pub verified: bool,
    /// Staff have let this account's badges be handed out although it is
    /// not verified.
    #[serde(default)]
    pub badge_allowed: bool,
    pub when: TimeString,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct BadgeHoldersResponse {
    pub holders: Vec<BadgeHolderInfo>,
    pub total_count: u32,
    pub page: u32,
    pub limit: u32,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct UserCountResponse {
    pub count: u64,
}

/// How many accounts existed at a moment in time.
///
/// Asked by the `/data` page, which reports a year's referrals and
/// contributions per account and so needs the population as it stood at the
/// end of that year rather than today's.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct UserCountAsOfRequest {
    /// Accounts joined strictly before this timestamp are counted.
    pub before: TimeString,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct UserDetailsListRequest {
    pub page: Option<u32>,
    pub limit: Option<u32>,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct UserDetails {
    pub user_id: Ulid,
    pub handle: String,
    pub first_name: String,
    pub last_name: String,
    pub primary_email: String,
    pub is_active: bool,
    pub is_staff: bool,
    pub is_superuser: bool,
    pub is_page_manager: bool,
    pub verified: bool,
    /// Staff have let this account's badges be handed out although it is
    /// not verified.
    #[serde(default)]
    pub badge_allowed: bool,
    pub date_joined: String,
    pub emails: Vec<UserEmail>,
    pub orcid: Option<String>,
}

/// The name an account goes by: its first and last names, or its handle
/// when it gave neither.
pub fn display_name(first_name: &str, last_name: &str, handle: &str) -> String {
    if first_name.is_empty() && last_name.is_empty() {
        handle.to_string()
    } else {
        format!("{first_name} {last_name}").trim().to_string()
    }
}

impl UserDetails {
    /// Returns the display name, preferring first/last name over handle
    pub fn display_name(&self) -> String {
        display_name(&self.first_name, &self.last_name, &self.handle)
    }

    /// Returns the user role as a display string
    /// Note: superuser is displayed as "staff" in the UI
    pub fn display_role(&self) -> &'static str {
        if self.is_superuser || self.is_staff {
            "staff"
        } else if self.is_page_manager {
            "page_manager"
        } else {
            "user"
        }
    }

    /// Returns the user role for form values (distinguishes superuser from staff)
    pub fn form_role(&self) -> &'static str {
        if self.is_superuser {
            "superuser"
        } else if self.is_staff {
            "staff"
        } else if self.is_page_manager {
            "page_manager"
        } else {
            "user"
        }
    }
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct UserDetailsListResponse {
    pub users: Vec<UserDetails>,
    pub total_count: u64,
    pub page: u32,
    pub limit: u32,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct UserDetailsSearchRequest {
    pub search: Option<String>,
    pub role: Option<String>,         // user, page_manager, staff
    pub email_status: Option<String>, // verified, unverified
    pub page: Option<u32>,
    pub limit: Option<u32>,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct UserDetailsCreateRequest {
    pub handle: String,
    pub first_name: String,
    pub last_name: String,
    pub primary_email: String,
    pub password: String,
    pub role: String, // user, page_manager, staff
    pub verified: bool,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct UserDetailsUpdateRequest {
    pub user_id: Ulid,
    pub handle: String,
    pub first_name: String,
    pub last_name: String,
    pub primary_email: String,
    pub new_password: Option<String>, // None means don't change password
    pub role: String,                 // user, page_manager, staff
    pub verified: bool,
    /// Staff have let this account's badges be handed out although it is
    /// not verified.
    #[serde(default)]
    pub badge_allowed: bool,
    pub is_active: bool,
    pub orcid: Option<String>,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct UserDetailsDeleteRequest {
    pub user_id: Ulid,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct UserDetailsResponse {
    pub user: UserDetails,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct UserDetailsDeleteResponse {
    pub success: bool,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct UserDetailsGetRequest {
    pub user_id: Ulid,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct UserDetailsBatchGetRequest {
    pub user_ids: Vec<Ulid>,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct UserNameMapping {
    pub user_id: Ulid,
    pub primary_email: String,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct UserDetailsBatchGetResponse {
    pub users: Vec<UserNameMapping>,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct PageManagerSyncRequest {
    pub user_ids: Vec<Ulid>, // All user IDs that should be page managers
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct PageManagerSyncResponse {
    pub updated_count: u64,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct PageManagerUpdateRequest {
    pub user_id: Ulid,
    pub is_page_manager: bool,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct PageManagerUpdateResponse {
    pub success: bool,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct AdminPasswordResetRequest {
    pub user_id: Ulid,
    pub email: String,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct AdminPasswordResetResponse {
    pub success: bool,
    pub message: String,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct UserEmailsRequest {
    pub user_id: Ulid,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct UserEmail {
    /// The row's own identifier, stable across edits to the address.
    ///
    /// The address itself is a natural key, not an identity: it changes when
    /// edited, and it is not reliably a URL path segment. Callers that need to
    /// name one of a user's addresses use this.
    pub email_id: i64,
    pub email: String,
    pub verified: bool,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct UserEmailsResponse {
    pub emails: Vec<UserEmail>,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct UserEmailAddRequest {
    pub user_id: Ulid,
    pub email: String,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct UserEmailUpdateRequest {
    pub user_id: Ulid,
    pub email_id: i64,
    pub new_email: String,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct UserEmailDeleteRequest {
    pub user_id: Ulid,
    pub email_id: i64,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct UserEmailToggleVerifiedRequest {
    pub user_id: Ulid,
    pub email_id: i64,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct UserEmailResponse {
    pub success: bool,
    pub message: String,
    pub emails: Vec<UserEmail>, // Return updated emails list
}

#[derive(serde::Serialize, serde::Deserialize, Debug, Clone)]
pub struct AdminAnalyticsRequest {
    // Empty for now - could add date ranges later
}

#[derive(serde::Serialize, serde::Deserialize, Debug, Clone)]
pub struct AdminAnalyticsResponse {
    pub total_users: u32,
    pub verified_users: u32,
    pub monthly_signups: u32,
    pub weekly_signups: u32,
    pub daily_signups: u32,
}

#[derive(serde::Serialize, serde::Deserialize, Debug, Clone)]
pub struct GeographicAnalyticsRequest {
    pub start_date: String, // Start date in YYYY-MM-DD format
    pub end_date: String,   // End date in YYYY-MM-DD format
}

#[derive(serde::Serialize, serde::Deserialize, Debug, Clone)]
pub struct GeographicStat {
    pub country: String,
    pub country_code: String,
    pub user_count: i64,
}

#[derive(serde::Serialize, serde::Deserialize, Debug, Clone)]
pub struct UserDetailsExportRequest {
    pub start_date: String, // Start date in YYYY-MM-DD format
    pub end_date: String,   // End date in YYYY-MM-DD format
    pub page: Option<u32>,  // Page number (1-indexed), for pagination
    pub limit: Option<u32>, // Number of users per page
}

#[derive(serde::Serialize, serde::Deserialize, Debug, Clone)]
pub struct UserDetailsExportResponse {
    pub users: Vec<UserDetails>,
}

#[derive(serde::Serialize, serde::Deserialize, Debug, Clone)]
pub struct GeographicAnalyticsResponse {
    pub stats: Vec<GeographicStat>,
}

#[derive(serde::Serialize, serde::Deserialize, Debug, Clone)]
pub struct ActivityAnalyticsRequest {
    pub start_date: String, // Start date in YYYY-MM-DD format
    pub end_date: String,   // End date in YYYY-MM-DD format
    pub page: u32,          // Page number (1-indexed)
    pub per_page: u32,      // Items per page
}

#[derive(serde::Serialize, serde::Deserialize, Debug, Clone)]
pub struct ActivityStat {
    pub date: String,
    pub new_users: i64,
    pub total_users_to_date: i64,
    pub verified_users_to_date: i64,
}

#[derive(serde::Serialize, serde::Deserialize, Debug, Clone)]
pub struct ActivityAnalyticsResponse {
    pub stats: Vec<ActivityStat>,
    pub total_count: usize, // Total number of days in date range
}

// Address Sets
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct AddressSetInfo {
    pub slug: String,
    pub name: String,
    pub created_at: String,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct AddressSetListRequest {}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct AddressSetListResponse {
    pub address_sets: Vec<AddressSetInfo>,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct AddressSetGetRequest {
    pub slug: String,
    pub page: Option<u32>,  // Page number (0-indexed), None = return all
    pub limit: Option<u32>, // Items per page, None = return all
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct AddressSetGetResponse {
    pub slug: String,
    pub name: String,
    pub addresses: Vec<String>,
    pub total_count: u64, // Total number of addresses in the set
    pub has_more: bool,   // Whether there are more pages available
}

// User Sets
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct UserSetInfo {
    pub slug: String,
    pub name: String,
    pub created_at: String,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct UserSetListRequest {}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct UserSetListResponse {
    pub user_sets: Vec<UserSetInfo>,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct UserSetGetRequest {
    pub slug: String,
    pub page: Option<u32>,  // Page number (0-indexed), None = return all
    pub limit: Option<u32>, // Items per page, None = return all
    pub evaluation_id: Option<String>, // If provided, use existing result set; if not, compute new one
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct UserSetGetResponse {
    pub slug: String,
    pub name: String,
    pub user_ids: Vec<Ulid>,
    pub total_count: u64,      // Total number of users in the set
    pub has_more: bool,        // Whether there are more pages available
    pub evaluation_id: String, // Identifier for this result set, use to release it when done
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct UserSetReleaseResultsRequest {
    pub evaluation_id: String,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct UserSetReleaseResultsResponse {
    pub success: bool,
}

// User Set Criteria
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, strum::EnumDiscriminants)]
#[strum_discriminants(derive(strum::EnumString, strum::AsRefStr))]
#[strum_discriminants(name(UserSetCriterionType))]
pub enum UserSetCriterion {
    HasTag {
        tag: String,
    },
    HasPointInRegion {
        geojson: String,
    },
    AffiliateParticipation {
        affiliate_id: Ulid,
        start: TimeString,
        end: TimeString,
    },
    IsPageManager,
    IsStaff,
    IsVerified,
    ExplicitList {
        user_ids: Vec<Ulid>,
    },
}

#[derive(
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
    serde::Serialize,
    serde::Deserialize,
    strum::EnumString,
    strum::AsRefStr,
)]
#[serde(rename_all = "lowercase")]
#[strum(serialize_all = "lowercase")]
pub enum CriterionOperation {
    Union,
    Intersect,
}

impl Default for CriterionOperation {
    fn default() -> Self {
        CriterionOperation::Union
    }
}

// Address Set CRUD
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct AddressSetCreateRequest {
    pub slug: String,
    pub name: String,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct AddressSetUpdateRequest {
    pub slug: String,
    pub name: String,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct AddressSetDeleteRequest {
    pub slug: String,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct AddressSetResponse {
    pub success: bool,
    pub message: String,
}

// Address Set Member Management
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct AddressSetAddMemberRequest {
    pub slug: String,
    pub email_address: String,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct AddressSetRemoveMemberRequest {
    pub slug: String,
    pub email_address: String,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct AddressSetMemberResponse {
    pub success: bool,
    pub message: String,
}

// User Set CRUD
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct UserSetCreateRequest {
    pub slug: String,
    pub name: String,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct UserSetUpdateRequest {
    pub slug: String,
    pub name: String,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct UserSetDeleteRequest {
    pub slug: String,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct UserSetResponse {
    pub success: bool,
    pub message: String,
}

// User Set Criteria Management
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct UserSetAddCriterionRequest {
    pub slug: String,
    pub criterion: UserSetCriterion,
    pub operation: CriterionOperation,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct UserSetRemoveCriterionRequest {
    pub slug: String,
    pub criterion_id: i64,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct UserSetCriterionResponse {
    pub success: bool,
    pub message: String,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct UserSetCriterionWithId {
    pub id: i64,
    pub criterion: UserSetCriterion,
    #[serde(default)]
    pub operation: CriterionOperation,
}

impl UserSetCriterionWithId {
    pub fn display_type(&self) -> &'static str {
        match &self.criterion {
            UserSetCriterion::HasTag { .. } => "HasTag",
            UserSetCriterion::HasPointInRegion { .. } => "HasPointInRegion",
            UserSetCriterion::AffiliateParticipation { .. } => "AffiliateParticipation",
            UserSetCriterion::IsPageManager => "IsPageManager",
            UserSetCriterion::IsStaff => "IsStaff",
            UserSetCriterion::IsVerified => "IsVerified",
            UserSetCriterion::ExplicitList { .. } => "ExplicitList",
        }
    }

    pub fn display_operation(&self) -> &'static str {
        match self.operation {
            CriterionOperation::Union => "OR",
            CriterionOperation::Intersect => "AND",
        }
    }
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct UserSetDetailResponse {
    pub slug: String,
    pub name: String,
    pub criteria: Vec<UserSetCriterionWithId>,
}

// User Display Info (for public display in reviews, forums, etc.)
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct UserDisplayInfoRequest {
    pub user_id: Ulid,
}

/// Display identity for a user who is being shown to somebody else. The
/// producer has already redacted `handle` and `image` for a private user,
/// so these fields are always safe to render; `private` is there so a
/// caller can go further and withhold the content itself, the way public
/// reviews do.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct UserDisplayInfo {
    pub user_id: Ulid,
    pub handle: String,
    pub image: String,
    pub private: bool,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct UserDisplayInfoBatchRequest {
    pub user_ids: Vec<Ulid>,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct UserDisplayInfoBatchResponse {
    pub users: Vec<UserDisplayInfo>,
}

/// Ask who wrote reviews, as a reader of them is told (`user.info.review_authors`).
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct ReviewAuthorsRequest {
    pub user_ids: Vec<Ulid>,
}

/// Someone whose reviews a reader may read, as orrery's
/// `Review.displayable()` has them: anyone whose account isn't protected,
/// named by their handle whether or not their profile is public.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct ReviewAuthor {
    pub user_id: Ulid,
    /// Their handle; empty when they have none.
    pub handle: String,
    /// Whether their profile is public, which their name then links to.
    pub public: bool,
    /// Their picture; empty when they have none.
    pub image: String,
}

/// The authors of the reviews asked about whose reviews a reader may read.
/// A protected account, and one that doesn't exist, is left out, and its
/// reviews with it.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct ReviewAuthorsResponse {
    pub authors: Vec<ReviewAuthor>,
}

// User Info for Email Sending (lightweight alternative to UserDetails)
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct UserEmailInfoRequest {
    pub user_id: Ulid,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct UserEmailInfo {
    pub user_id: Ulid,
    pub handle: String,
    pub first_name: String,
    pub last_name: String,
    pub primary_email: String,
    pub verified: bool,
    /// Staff have let this account's badges be handed out although it is
    /// not verified.
    #[serde(default)]
    pub badge_allowed: bool,
    pub accept_emails: bool,
    /// See [UserInfo::is_agent]. An agent account is sent no email.
    #[serde(default)]
    pub is_agent: bool,
}

// User lookup by email address
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct UserByEmailRequest {
    pub email: String,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct UserByEmailResponse {
    pub found: bool,
    pub user_id: Option<String>,
    pub handle: Option<String>,
    pub first_name: Option<String>,
    pub last_name: Option<String>,
    pub email: Option<String>,
}

// Recipient Search (for email sending UI)
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub enum RecipientFilter {
    Users,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct RecipientSearchRequest {
    pub query: String,
    pub limit: Option<u32>,
    pub filter: Option<RecipientFilter>,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct RecipientSearchResponse {
    pub results: Vec<RecipientSearchResult>,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
#[serde(tag = "type")]
pub enum RecipientSearchResult {
    Email {
        email: String,
    },
    User {
        user_id: String,
        display_name: String,
        email: String,
    },
    UserSet {
        slug: String,
        name: String,
    },
    AddressSet {
        slug: String,
        name: String,
    },
}

// Bookmarks
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct BookmarkCreateRequest {
    pub user_id: Ulid,
    pub project_id: String,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct BookmarkCreateResponse {
    pub success: bool,
    pub message: String,
}

/// Withdraw a save. Answered with whether there was one to withdraw.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct BookmarkDeleteRequest {
    pub user_id: Ulid,
    pub project_id: String,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct BookmarkCheckRequest {
    pub user_id: Ulid,
    pub project_id: String,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct BookmarkCheckResponse {
    pub has_bookmark: bool,
}

// Project joins

/// What made someone a participant in a project: the evidence a join rests
/// on. A visit to a project's website is not a join, nor is signing up or
/// signing in on its page; those are counted as what they are.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "database", derive(sqlx::Type))]
#[cfg_attr(feature = "database", sqlx(rename_all = "snake_case"))]
pub enum JoinSource {
    /// A confirmed join copied from orrery, by whatever orrery's rules were,
    /// which included following some projects out to their websites. Made
    /// only by the join sync, never asked for over `user.joins.create`.
    LegacyOrrery,

    /// They said so themselves ("I already joined").
    Explicit,

    /// A contribution of theirs was credited to the project.
    Participation,

    /// They connected their account on the project's platform from the
    /// project's page, which is what lets their contributions be credited.
    PlatformConnect,
}

/// Join someone to a project (`user.joins.create`). Joining a project they
/// have already joined adds nothing, except that anything hydra records
/// replaces the source of orrery's copy: it says more than orrery's rules did.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct ProjectJoinRequest {
    pub user_id: Ulid,
    pub project_id: String,
    pub source: JoinSource,
}

/// Someone's word that they went to a project's site and didn't join it
/// (`user.declines.create`), and why: one of the reasons the dashboard
/// offers (`project_stats::Reason`'s code), or their own words. A later
/// word replaces an earlier one, and a join replaces it.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct ProjectDeclineRequest {
    pub user_id: Ulid,
    pub project_id: Ulid,
    pub reason: String,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct ProjectJoinResponse {
    pub success: bool,
    pub message: String,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct ProjectJoinCheckRequest {
    pub user_id: Ulid,
    pub project_id: String,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct ProjectJoinCheckResponse {
    pub has_joined: bool,
}

/// Batch request for per-entity engagement counts. Used by
/// `user.joins.count_by_projects` and `user.bookmarks.count_by_projects`
/// to decorate the dashboard's owned-entity listings.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct EntityCountsRequest {
    pub entity_ids: Vec<String>,
}

/// How many joins one figure covers.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct JoinCount {
    /// Every join, orrery's copies included: the figure as it has always
    /// been read.
    pub total: i64,

    /// Of those, the joins hydra recorded itself since it became the primary
    /// server; `None` until it has been.
    pub since_primary: Option<i64>,
}

/// How many people have joined each of the requested projects
/// (`user.joins.count_by_projects`, asked with an [`EntityCountsRequest`]).
#[derive(Debug, Default, Clone, serde::Serialize, serde::Deserialize)]
pub struct JoinCountsByProjectsResponse {
    /// When hydra became the primary server, which each
    /// [`JoinCount::since_primary`] counts from; `None` until it has been.
    pub primary_since: Option<TimeString>,

    /// One pair per requested id that anyone has joined; ids no one has
    /// joined are omitted.
    pub counts: Vec<(String, JoinCount)>,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct EntityCountsResponse {
    /// One `(entity_id, count)` pair per requested id that has a
    /// nonzero count; ids with no rows are omitted.
    pub counts: Vec<(String, i64)>,
}

// List all project joins for a user (for API check-join endpoint)
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct UserJoinsListRequest {
    pub opaque_id: String,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct UserJoinsListResponse {
    pub found: bool,
    pub projects: Vec<UserJoinEntry>,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct UserJoinEntry {
    pub project_id: String,
}

// List all users who opted out of AI
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct AiOptedOutRequest {}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct AiOptedOutResponse {
    pub opted_out: Vec<AiOptedOutEntry>,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct AiOptedOutEntry {
    pub opaque_id: String,
    pub opted_out_at: Option<String>,
}

// Permissions
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct PermissionCheckRequest {
    pub user_id: String, // ULID
    pub resource_type: String,
    pub resource_id: String,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct PermissionCheckResponse {
    pub has_permission: bool,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct PermissionGrantRequest {
    pub user_id: String,
    pub resource_type: String,
    pub resource_id: String,
    pub permission: String,
    pub granted_by: String,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct PermissionRevokeRequest {
    pub user_id: String,
    pub resource_type: String,
    pub resource_id: String,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct PermissionListRequest {
    pub user_id: String,
    pub resource_type: Option<String>,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct Permission {
    pub user_id: String,
    pub resource_type: String,
    pub resource_id: String,
    pub permission: String,
    pub granted_by: String,
    pub granted_at: String,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct PermissionListResponse {
    pub permissions: Vec<Permission>,
}

// ============================================================================
// User Matching (for API participation recording)
// ============================================================================

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub enum IdentifierType {
    Hashed,    // SHA256 hash of email
    Opaque,    // User's opaque_id UUID
    Email,     // Plaintext email
    LinkToken, // Link token string
    Ulid,      // User's ULID (hydra user_id == orrery User.ulid)
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct UserMatchRequest {
    pub identifier: String,
    pub identifier_type: IdentifierType,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct UserMatchResponse {
    pub user_id: Option<String>, // ULID, None = no match (discard for privacy)
}

// ============================================================================
// Legacy Profile ID Lookup (for v1 API compat)
// ============================================================================

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct ProfileIdLookupRequest {
    pub identifier: String,
    pub identifier_type: ProfileIdLookupType,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub enum ProfileIdLookupType {
    Email,
    Hashed,
    LegacyProfileId,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct ProfileIdLookupResponse {
    pub user_id: Option<String>,
    pub legacy_profile_id: Option<i64>,
    pub opaque_id: Option<String>,
    pub known: bool,
    /// Whether the user permits their contributions to be recorded. Defaults to
    /// true (and is meaningless when `known` is false).
    #[serde(default = "crate::message::default_true")]
    pub track_contributions: bool,
}

// ============================================================================
// Training-state export (for /api/training-state.json)
// ============================================================================

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct TrainingStatesRequest {}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct FoundationsStateEntry {
    /// The user's opaque id.
    pub person: String,
    /// Derived Foundations state name (e.g. "hour1", "squirrel", "bookmark2",
    /// "badge"); only users past the initial state are included.
    pub state: String,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct TrainingStatesResponse {
    pub states: Vec<FoundationsStateEntry>,
}

// ============================================================================
// Ambassador map (for /api/ambassador_map.geojson)
// ============================================================================

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct AmbassadorPassedLocationsRequest {}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct AmbassadorLocation {
    pub city: String,
    pub state: String,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct AmbassadorPassedLocationsResponse {
    pub locations: Vec<AmbassadorLocation>,
}

// ============================================================================
// Ambassador directory listing (for the sitemap)
// ============================================================================

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct AmbassadorDirectoryListingRequest {}

/// Every ambassador the public directory lists, each of whom has a public
/// profile.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct AmbassadorDirectoryListingResponse {
    pub user_ids: Vec<Ulid>,
}

// ============================================================================
// API User Creation (for v1 API compat)
// ============================================================================

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct ApiCreateUserRequest {
    pub email: String,
    pub handle: Option<String>,
    pub first_name: Option<String>,
    pub last_name: Option<String>,
    pub zipcode: Option<String>,
    pub password: Option<String>,
    /// Account origin (the v1 API sets "API"). Applied to newly-created users.
    #[serde(default)]
    pub origin: Option<String>,
    /// Referring project slug, recorded on newly-created users.
    #[serde(default)]
    pub referer: Option<String>,
    /// Opaque caller-supplied user-type code, stored as misc `{"user_type": N}`.
    #[serde(default)]
    pub user_type: Option<String>,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct ApiCreateUserResponse {
    pub user_id: String,
    pub legacy_profile_id: Option<i64>,
    pub opaque_id: Option<String>,
    pub already_existed: bool,
}

// ============================================================================
// API Key Management
// ============================================================================

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct UserApiKeyRequest {
    pub user_id: String, // ULID
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct UserApiKeyResponse {
    pub api_key: String,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct UserOpaqueIdRequest {
    pub user_id: String, // ULID
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct UserOpaqueIdResponse {
    pub opaque_id: Option<String>, // UUID string, None if not set
}

// ============================================================================
// API Key Validation
// ============================================================================

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct ValidateApiKeyRequest {
    pub api_key: String,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct ValidateApiKeyResponse {
    pub valid: bool,
    pub user_id: Option<String>, // ULID if valid
    pub is_staff: bool,
    pub is_superuser: bool,
    /// Whether the key's user is flagged to auto-affiliate the projects they
    /// create via the API. Defaults to false.
    #[serde(default)]
    pub automatic_affiliate: bool,
    /// Whether the project reviewers hear of each project the key's user
    /// adds via the API. Defaults to true, as orrery's flag does.
    #[serde(default = "notify_reviewers_by_default")]
    pub api_projects_notify_reviewers: bool,
    /// The project (ULID) the key's user puts the projects they add via the
    /// API under, if any.
    #[serde(default)]
    pub umbrella_project_id: Option<String>,
    /// The key's user's primary email address.
    #[serde(default)]
    pub email: Option<String>,
}

fn notify_reviewers_by_default() -> bool {
    true
}

// ============================================================================
// Articulate Workflow Progress
// ============================================================================

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct WorkflowProgressRequest {
    pub user_id: String, // ULID
    pub workflow: WorkflowType,
    pub step: String, // e.g., "hour1", "tutorial", "squirrel"
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct WorkflowProgressResponse {
    pub success: bool,
    pub badge_granted: bool, // True if this step completion triggered a badge
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum WorkflowType {
    Foundations,
    LibrariesHubs,
    DataLiteracy,
    HigherEd,
    DataEthics,
    Ideal,
    Ambassador,
    K12,
}

impl WorkflowType {
    /// Stable identifier used as the per-training SSE event name (and in URLs).
    /// Both the user-service (which publishes progress events) and the frontend
    /// training pages (which listen for them) must agree on these.
    pub fn slug(self) -> &'static str {
        match self {
            WorkflowType::Foundations => "foundations",
            WorkflowType::LibrariesHubs => "libraries-hubs",
            WorkflowType::DataLiteracy => "data-literacy",
            WorkflowType::HigherEd => "higher-ed",
            WorkflowType::DataEthics => "data-ethics",
            WorkflowType::Ideal => "ideal",
            WorkflowType::Ambassador => "ambassador",
            WorkflowType::K12 => "k12",
        }
    }

    /// Resolve orrery's `CountedRedirect.statemachine` spelling — the
    /// lowercased Django model class name — to a workflow. Tracked go links
    /// carry these, so a visit can advance a training; the accompanying
    /// `transition` is the step name, which both sides already spell the same
    /// way ("tutorial", "list", …).
    /// The step name the user service records, for a step named the way
    /// orrery's state machine signals name it.
    ///
    /// Go links are synced from orrery and carry orrery's spelling: the
    /// Foundations tutorial's own link says `hour1`, which is the signal
    /// `FoundationsState` takes, where this side records the same thing as
    /// `tutorial`; Libraries as Hubs likewise says `hour2`. The other
    /// trainings spell their steps the same way on both sides.
    pub fn canonical_step(self, step: &str) -> String {
        match (self, step) {
            (WorkflowType::Foundations, "hour1") | (WorkflowType::LibrariesHubs, "hour2") => {
                "tutorial".to_string()
            }
            _ => step.to_string(),
        }
    }

    pub fn from_statemachine(name: &str) -> Option<WorkflowType> {
        match name.to_ascii_lowercase().as_str() {
            "foundationsstate" => Some(WorkflowType::Foundations),
            "librarieshubsstate" => Some(WorkflowType::LibrariesHubs),
            "dataliteracystate" => Some(WorkflowType::DataLiteracy),
            "higheredstate" => Some(WorkflowType::HigherEd),
            "dataethicsstate" => Some(WorkflowType::DataEthics),
            "idealstate" => Some(WorkflowType::Ideal),
            "ambassadorstate" => Some(WorkflowType::Ambassador),
            "k12state" => Some(WorkflowType::K12),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct WorkflowStatusRequest {
    pub user_id: String, // ULID
    pub workflow: WorkflowType,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct WorkflowStatusResponse {
    pub current_step: Option<String>, // Current step identifier, None if not started
    pub completed_steps: Vec<String>, // All completed steps
    pub badge_granted: bool,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct WorkflowTutorialCountRequest {
    pub workflow: WorkflowType,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct WorkflowTutorialCountResponse {
    pub count: i64, // Platform-wide tally of completed tutorials for this workflow
}

/// One stage in a training funnel: the number of users who reached it. Stages
/// are ordered start -> finish, so counts are monotonically non-increasing.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct FunnelStage {
    pub label: String,
    pub count: i64,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct WorkflowFunnel {
    pub name: String,
    pub stages: Vec<FunnelStage>,
    /// Optional clarification (e.g. when steps are alternatives, not a sequence).
    pub note: Option<String>,
}

/// Everyone carrying a given tag (`user.tags.cohort`).
#[derive(Debug, Default, Clone, serde::Serialize, serde::Deserialize)]
pub struct TagCohortRequest {
    /// The tag that defines the cohort. An empty tag matches nobody, so a
    /// caller cannot accidentally ask for every account on the site.
    pub tag: String,
}

/// One member of a tag cohort, with every tag they carry.
///
/// The whole tag set travels rather than a handful of pre-computed flags,
/// because what a report wants to know about a cohort ("did they finish
/// Foundations?", "are they a Champion?") is a question about tags, and
/// answering it here would put one report's definitions inside the user
/// service.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct TagCohortMember {
    pub user_id: Ulid,
    pub email: String,
    pub first_name: String,
    pub last_name: String,
    /// When the account was created.
    pub date_joined: String,
    pub tags: Vec<String>,
}

/// A page of user locations for the staff user map (`user.points.page`).
///
/// Paged because the map covers every account that has a location, which is
/// far more than fits in one NATS message.
#[derive(Debug, Default, Clone, serde::Serialize, serde::Deserialize)]
pub struct UserPointsRequest {
    pub offset: i64,
    pub limit: i64,
}

/// A page of user locations, each already rendered as a GeoJSON geometry.
///
/// A short page means the end of the data: the caller stops when it gets fewer
/// points than it asked for.
#[derive(Debug, Default, Clone, serde::Serialize, serde::Deserialize)]
pub struct UserPointsResponse {
    pub points: Vec<String>,
}

/// How many projects each of these people has joined
/// (`user.joins.count_by_users`).
#[derive(Debug, Default, Clone, serde::Serialize, serde::Deserialize)]
pub struct JoinCountsByUsersRequest {
    pub user_ids: Vec<String>,
}

#[derive(Debug, Default, Clone, serde::Serialize, serde::Deserialize)]
pub struct JoinCountsByUsersResponse {
    /// When hydra became the primary server, which each
    /// [`JoinCount::since_primary`] counts from; `None` until it has been.
    pub primary_since: Option<TimeString>,

    /// `(user_id, joins)`. People with no joins are absent.
    pub counts: Vec<(String, JoinCount)>,
}

/// A staff member asking to take on another user's identity
/// (`user.admin.masquerade`).
///
/// The staff member's own id travels with the request because the audit row is
/// written by the same call that hands over the identity — there is no way to
/// obtain the session without leaving the record.
#[derive(Debug, Default, Clone, serde::Serialize, serde::Deserialize)]
pub struct MasqueradeRequest {
    /// The staff member doing it.
    pub staff_user_id: String,
    /// Any email address belonging to the account to become.
    pub email: String,
}

/// Who has shown interest in any of a set of projects
/// (`user.interest.by_projects`).
///
/// Interest means having joined a project, bookmarked it, or reviewed it.
/// Reviews live in the log service, so the caller looks those reviewers up
/// first and passes them in; this endpoint unions all three sources and
/// resolves everyone's details in one pass, so the report never has to
/// deduplicate people itself.
#[derive(Debug, Default, Clone, serde::Serialize, serde::Deserialize)]
pub struct InterestedRequest {
    pub project_ids: Vec<String>,
    /// Users the caller already knows reviewed one of the projects.
    pub reviewer_ids: Vec<String>,
}

/// One interested person, and how their interest showed.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct InterestedUser {
    pub user_id: Ulid,
    pub first_name: String,
    pub last_name: String,
    pub email: String,
    pub joined: bool,
    pub bookmarked: bool,
    pub reviewed: bool,
}

/// Platform-wide engagement funnel for every training workflow (the
/// training-analytics staff report).
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct WorkflowFunnelResponse {
    pub funnels: Vec<WorkflowFunnel>,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct PermissionListByResourceRequest {
    pub resource_type: String,
    pub resource_id: String,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct PermissionListByResourceResponse {
    pub permissions: Vec<Permission>,
}

// ============================================================================
// Communities
// ============================================================================

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct CommunityInfo {
    pub community_id: Ulid,
    pub name: String,
    pub slug: String,
    pub subtitle: String,
    pub intro: String,
    pub description: String,
    pub image_url: String,
    pub partner_tag: String,
    pub topics: Vec<String>,
    pub external_url: String,
    pub active: bool,
    pub featured: bool,
    pub exclusive: bool,
    pub sort_order: i32,
    pub member_count: i64,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct CommunityListRequest {
    pub active_only: bool,
    pub featured_only: bool,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct CommunityListResponse {
    pub communities: Vec<CommunityInfo>,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct CommunityGetRequest {
    pub slug: String,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct CommunityCreateRequest {
    pub name: String,
    pub slug: String,
    pub subtitle: String,
    pub intro: String,
    pub description: String,
    pub image_url: String,
    pub partner_tag: String,
    pub topics: Vec<String>,
    pub external_url: String,
    pub active: bool,
    pub featured: bool,
    pub exclusive: bool,
    pub sort_order: i32,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct CommunityUpdateRequest {
    pub community_id: Ulid,
    pub name: String,
    pub slug: String,
    pub subtitle: String,
    pub intro: String,
    pub description: String,
    pub image_url: String,
    pub partner_tag: String,
    pub topics: Vec<String>,
    pub external_url: String,
    pub active: bool,
    pub featured: bool,
    pub exclusive: bool,
    pub sort_order: i32,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct CommunityDeleteRequest {
    pub community_id: Ulid,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct CommunityJoinRequest {
    pub community_id: Ulid,
    pub user_id: Ulid,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct CommunityLeaveRequest {
    pub community_id: Ulid,
    pub user_id: Ulid,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct CommunityMemberCheckRequest {
    pub community_id: Ulid,
    pub user_id: Ulid,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct CommunityMemberCheckResponse {
    pub is_member: bool,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct UserCommunitiesRequest {
    pub user_id: Ulid,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct UserCommunitiesResponse {
    pub communities: Vec<CommunityInfo>,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct CommunitySuccessResponse {
    pub success: bool,
    pub message: String,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct CommunityMembership {
    pub user_id: Ulid,
    pub handle: String,
    pub first_name: String,
    pub last_name: String,
    pub primary_email: String,
    pub joined_at: String,
}

impl CommunityMembership {
    pub fn display_name(&self) -> String {
        display_name(&self.first_name, &self.last_name, &self.handle)
    }
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct CommunityMembersRequest {
    pub community_id: Ulid,
    pub page: Option<u32>,
    pub limit: Option<u32>,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct CommunityMembersResponse {
    pub members: Vec<CommunityMembership>,
    pub total_count: u64,
    pub page: u32,
    pub limit: u32,
}

// ============================================================================
// Certificates
// ============================================================================

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct CertificateCreateRequest {
    pub user_id: Ulid,
    pub project: String,
    pub mode: String,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct CertificateCreateResponse {
    pub certificate_id: Ulid,
    pub already_existed: bool,
}

/// Where an account stands in the Citizen Science Champion and SciStarter
/// Ambassador programs. Both programs' resource pages gate their contents on
/// this, so one question answers for both rather than each page asking its own.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct ProgramStatusRequest {
    pub user_id: Ulid,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct ProgramStatusResponse {
    pub has_champion_cert: bool,
    pub is_ambassador: bool,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct CertificateCheckRequest {
    pub user_id: Ulid,
    pub project: String,
    pub mode: String,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct CertificateCheckResponse {
    pub exists: bool,
    pub certificate_id: Option<Ulid>,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct UserCertificatesRequest {
    pub user_id: Ulid,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct UserCertificatesResponse {
    pub certificates: Vec<CertificateInfo>,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct CertificateInfo {
    pub certificate_id: Ulid,
    pub created_at: String,
    pub user_id: Ulid,
    pub project: String,
    pub mode: String,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct CertificateGetRequest {
    pub certificate_id: Ulid,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct CertificateGetResponse {
    pub certificate_id: Ulid,
    pub created_at: String,
    pub user_id: Ulid,
    pub project: String,
    pub mode: String,
    pub display_name: String,
}

// ============================================================================
// iNaturalist
// ============================================================================

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct InatListUsersRequest {
    pub offset: i64,
    pub limit: i64,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct InatUser {
    pub user_id: Ulid,
    pub inat_username: String,
    pub inat_last_update: Option<String>,
    /// When this account named that iNaturalist username, and so the earliest
    /// observation the importer will credit. `None` means the connection
    /// predates the August 2026 policy; see `common::linked_platform`.
    pub inat_linked_at: Option<String>,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct InatUpdateLastSync {
    pub user_id: Ulid,
    pub inat_last_update: String,
}

/// Which SciStarter project an iNaturalist observation is credited to, as
/// `frontend.inaturalist.projects` answers it.
///
/// The mapping is the `inat_project_id` field of the frontend's projects, so
/// the importer asks for it once per sweep rather than keeping a copy that
/// nothing would update. An observation in none of `projects` is credited to
/// `fallback`, the iNaturalist project itself, as orrery's importer does.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct InatProjectMap {
    pub projects: Vec<InatProject>,
    pub fallback: Ulid,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct InatProject {
    pub inat_project_id: i64,
    pub project_id: Ulid,
}

// ============================================================================
// Zooniverse
// ============================================================================

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct ZooniverseListLinksRequest {
    pub offset: i64,
    pub limit: i64,
}

/// One account's Zooniverse connection.
///
/// The classification importer works from a project's whole history and has
/// no `users` table of its own to consult, so it asks for these and floors
/// each credit against the matching entry.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct ZooniverseLink {
    pub user_id: Ulid,
    /// `None` means the connection predates the August 2026 policy; see
    /// `common::linked_platform`.
    pub zooniverse_linked_at: Option<String>,
    /// The Panoptes account the username names, which is what a
    /// classification is attributed to. `None` until it has been
    /// identified, and an account that isn't identified is credited nothing.
    #[serde(default)]
    pub zooniverse_id: Option<i64>,
    /// When the user sync brought `zooniverse_id` here from orrery. `None`
    /// when it was found here, or arrived before this was recorded.
    #[serde(default)]
    pub zooniverse_id_received_at: Option<String>,
}

/// A Panoptes account: the id classifications are attributed to, and the
/// login as its owner spells it.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ZooniverseAccount {
    pub id: i64,
    pub login: String,
}

/// An account naming a Zooniverse login whose Panoptes account is unknown
/// and due to be asked about. Answered by `user.zooniverse.to_identify`.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct ZooniverseIdentityQuestion {
    pub user_id: Ulid,
    pub zooniverse_username: String,
}

/// What Panoptes said about an account's Zooniverse login, for
/// `user.zooniverse.record_identity`.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct ZooniverseIdentityAnswer {
    pub user_id: Ulid,
    /// The username as it stood when it was looked up. Nothing is recorded
    /// unless the account still names it, so an answer about a username
    /// somebody has since replaced can't land on its replacement.
    pub looked_up: String,
    /// `None` when Panoptes has no account with that login.
    pub account: Option<ZooniverseAccount>,
}

// ============================================================================
// Legacy user-id lookup
// ============================================================================

/// Look up a hydra user_id by orrery's User-level legacy id. Distinct
/// from `user.profile.lookup` which deals with Profile-level legacy
/// ids (`legacy_v*_profile_id`). This handler only inspects
/// `legacy_v3_id` and `legacy_v2_id`.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct UserLegacyIdLookupRequest {
    pub legacy_id: i32,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct UserLegacyIdLookupResponse {
    pub user_id: Option<Ulid>,
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A `Signup` as a service built before `attribution` existed sends it.
    #[derive(serde::Serialize)]
    struct SignupWithoutAttribution {
        handle: String,
        email: String,
        password: String,
        newsletter: bool,
        zipcode: String,
        protected: bool,
        point: Option<String>,
        tags: Vec<String>,
        disabled_password: bool,
        badgeclass: Option<crate::badge::Badge>,
    }

    #[test]
    fn a_signup_from_an_older_sender_decodes_with_no_attribution() {
        let old = SignupWithoutAttribution {
            handle: "ada".to_string(),
            email: "ada@example.invalid".to_string(),
            password: String::new(),
            newsletter: false,
            zipcode: "12345".to_string(),
            protected: false,
            point: None,
            tags: vec!["signup-noyce".to_string()],
            disabled_password: false,
            badgeclass: None,
        };

        let signup: Signup = flexbuffers::from_slice(&flexbuffers::to_vec(&old).unwrap()).unwrap();

        assert_eq!(signup.attribution, Attribution::default());
        assert_eq!(signup.tags, ["signup-noyce"]);
    }

    #[test]
    fn a_signup_carries_its_attribution() {
        let attribution = Attribution {
            referer: "https://www.google.com/".to_string(),
            origin: "/project/123".to_string(),
            utm_source: "newsletter".to_string(),
            ..Attribution::default()
        };
        let signup = Signup {
            handle: "ada".to_string(),
            email: "ada@example.invalid".to_string(),
            password: String::new(),
            newsletter: false,
            zipcode: "12345".to_string(),
            protected: false,
            point: None,
            tags: vec![],
            disabled_password: false,
            badgeclass: None,
            attribution: attribution.clone(),
            pending_transitions: vec![],
        };

        let decoded: Signup =
            flexbuffers::from_slice(&flexbuffers::to_vec(&signup).unwrap()).unwrap();

        assert_eq!(decoded.attribution, attribution);
    }

    fn basic_info(public: bool, protected: bool) -> BasicInfo {
        BasicInfo {
            user_id: Ulid::nil(),
            handle: "ada-district-1234".to_string(),
            is_staff: false,
            is_superuser: false,
            public,
            protected,
            needs_point: false,
            is_agent: false,
        }
    }

    #[test]
    fn a_protected_user_is_never_named_to_anybody() {
        let protected = basic_info(true, true);

        assert!(protected.is_private());
        assert_eq!(protected.display_handle(), PRIVATE_DISPLAY_NAME);
    }

    #[test]
    fn a_quiet_profile_is_also_unnamed() {
        assert_eq!(
            basic_info(false, false).display_handle(),
            PRIVATE_DISPLAY_NAME
        );
    }

    #[test]
    fn a_public_user_is_named_by_their_handle() {
        let public = basic_info(true, false);

        assert!(!public.is_private());
        assert_eq!(public.display_handle(), "ada-district-1234");
    }

    #[test]
    fn the_protecting_signup_tags_are_recognized() {
        assert!(signup_needs_protection(&["girlscout".to_string()]));
        assert!(signup_needs_protection(&["laplstudent".to_string()]));
        // The tag arrives from partner-authored URLs, in whatever case they
        // wrote it, and only some paths lowercase it on the way here.
        assert!(signup_needs_protection(&["LAPLstudent".to_string()]));
        assert!(signup_needs_protection(&[" GirlScout ".to_string()]));
        // And in whatever punctuation: a partner writing the tag as a hashtag
        // is writing the same tag, and a minor's account turning on that is
        // not a trade worth making.
        assert!(signup_needs_protection(&["#girlscout".to_string()]));
        assert!(signup_needs_protection(&[" #GirlScout ".to_string()]));
        assert!(signup_needs_protection(&[
            "some-partner".to_string(),
            "girlscout".to_string(),
        ]));
    }

    /// The one spelling everything that writes or matches a tag agrees on.
    ///
    /// Kept in step with orrery's `normalize_tag`, and depended on by more
    /// than the mirror: a name written one way and matched another is how a
    /// protecting tag lands on an account without protecting it.
    #[test]
    fn a_tag_has_one_spelling() {
        assert_eq!(normalize_tag(" #GirlScout "), "girlscout");
    }

    /// A volunteer carries both tags, and orrery's list is ordered so the
    /// volunteer welcome wins. A set would lose that, and the two cohorts
    /// would be welcomed at random.
    #[test]
    fn a_girl_scout_volunteer_is_welcomed_as_a_volunteer_not_a_scout() {
        assert_eq!(
            welcome_trigger_for_signup(&[
                "girlscout".to_string(),
                "girlscout-volunteer".to_string()
            ]),
            Some(TriggerEvent::UserWelcomeGirlScoutVolunteer)
        );
    }

    #[test]
    fn a_girl_scout_is_welcomed_as_one_however_the_tag_is_spelled() {
        for spelling in [" #GirlScout ", "girlscout", "GIRLSCOUT"] {
            assert_eq!(
                welcome_trigger_for_signup(&[spelling.to_string()]),
                Some(TriggerEvent::UserWelcomeGirlScout),
                "{spelling}"
            );
        }
    }

    /// Every other signup gets the generic welcome, including one carrying a
    /// tag that means something else entirely.
    #[test]
    fn any_other_cohort_gets_the_generic_welcome() {
        assert_eq!(welcome_trigger_for_signup::<String>(&[]), None);
        assert_eq!(
            welcome_trigger_for_signup(&["laplstudent".to_string()]),
            None
        );
        assert_eq!(normalize_tag("their-campaign"), "their-campaign");
        assert_eq!(normalize_tag("#a"), "a");

        // Punctuation and space is not a tag at all.
        assert_eq!(normalize_tag(" ## "), "");
        assert_eq!(normalize_tag(""), "");

        // Idempotent, so a name that has been through here once can go through
        // again -- which it does, every time a stored tag is matched.
        for raw in [" #GirlScout ", "their-campaign", "#a", " ## "] {
            assert_eq!(normalize_tag(&normalize_tag(raw)), normalize_tag(raw));
        }
    }

    #[test]
    fn an_ordinary_signup_is_not_protected() {
        assert!(!signup_needs_protection(&["some-partner".to_string()]));
        assert!(!signup_needs_protection(&["girlscouts".to_string()]));
        assert!(!signup_needs_protection::<String>(&[]));
    }

    /// Adding a cohort is adding a string to the list, so the whole list is
    /// run through its predicate here rather than growing a case per
    /// partner. The list is duplicated from orrery and nothing checks that
    /// the two agree, so a string that only reached one codebase at least
    /// cannot also go untested in the one it reached.
    #[test]
    fn every_listed_tag_is_recognized() {
        for tag in PROTECTED_SIGNUP_TAGS {
            assert!(
                signup_needs_protection(&[tag.to_string()]),
                "{tag} is listed as protecting and is not recognized"
            );
        }
    }

    /// The stored spelling is orrery's, and a row is read back through
    /// `parse`, so the two must agree for every badge.
    #[test]
    fn every_signup_tag_badge_reads_back_its_own_spelling() {
        for badge in SignupTagBadge::ALL {
            assert_eq!(SignupTagBadge::parse(badge.as_str()), Some(badge));
        }

        assert_eq!(SignupTagBadge::parse("Foundations"), None);
    }

    #[test]
    fn only_protection_bars_sending() {
        assert!(!basic_info(true, true).may_send_messages());
        assert!(!basic_info(false, true).may_send_messages());
        assert!(basic_info(false, false).may_send_messages());
        assert!(basic_info(true, false).may_send_messages());
    }
}

/// Asks user-service for the accounts deleted after the deletion `after`
/// (0 for all of them), in the order they were deleted. See
/// `common::user_deletions`.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct UserDeletionsRequest {
    pub after: i64,
}

/// A page of deleted accounts, in the order they were deleted; empty once
/// every deletion has been handed out.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct UserDeletionsResponse {
    pub deletions: Vec<UserDeletion>,
}

/// An account deleted, and where its deletion falls in the order of them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct UserDeletion {
    pub seq: i64,
    pub user_id: Ulid,
}
