use serde::{Deserialize, Serialize};
use ulid::Ulid;

#[cfg(feature = "database")]
use crate::timestring::TimeString;

/// Mailbox used as the Reply-To when an email is marked no-reply. Replies sent
/// here are not read by anyone; the point is to keep them out of a staffed inbox.
pub const NOREPLY_ADDRESS: &str = "noreply@scistarter.org";

/// The Reply-To list for an email, given whether it is marked no-reply.
pub fn noreply_reply_to(reply_to_noreply: bool) -> Option<Vec<String>> {
    reply_to_noreply.then(|| vec![NOREPLY_ADDRESS.to_string()])
}

// ============================================================================
// Send Request Messages
// ============================================================================

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SendEmailRequest {
    pub template_html: String,
    pub subject: String, // Email subject (will be processed for merge fields)
    pub recipients: Vec<EmailRecipient>,
    pub data_sets: Vec<String>, // Names of data sets to use
    pub additional_data: Option<Vec<(String, String)>>, // Custom merge fields
    /// Optional Reply-To addresses for the message. When set, replies from the
    /// recipient are directed here instead of to the send-from address.
    #[serde(default)]
    pub reply_to: Option<Vec<String>>,
    /// Send without any offer to unsubscribe: no link in the footer and no
    /// one-click header. For an email its recipient cannot opt out of, where
    /// the offer would be a promise nothing keeps.
    #[serde(default)]
    pub no_unsubscribe: bool,
    /// Which email this is, to count its opens under. `None` leaves its opens
    /// uncounted, as for transactional mail and for staff trying out an email
    /// on themselves.
    #[serde(default)]
    pub open_label: Option<String>,
    /// One of many copies of a message that goes to each person in a request
    /// of its own. Nobody is waiting for it, so it is sent after the mail that
    /// somebody is waiting for, as a mailing to a set of people is.
    #[serde(default)]
    pub bulk: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum EmailRecipient {
    Email(String),
    UserId(Ulid),
    UserSet { slug: String },
    AddressSet { slug: String },
}

impl EmailRecipient {
    /// Whether this is a set of people, rather than one named person.
    pub fn is_set(&self) -> bool {
        matches!(self, Self::UserSet { .. } | Self::AddressSet { .. })
    }
}

/// Send a stored email, by its slug, to one user now
/// (`emailer.stored.send`, answered with a [`SendEmailResponse`]).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SendStoredEmailRequest {
    pub slug: String,
    pub user_id: Ulid,
    pub additional_data: Option<Vec<(String, String)>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SendEmailResponse {
    pub sending_id: Ulid,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AddTargetsToSendingRequest {
    pub sending_id: Ulid,
    pub recipients: Vec<EmailRecipient>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AddTargetsToSendingResponse {
    pub success: bool,
}

// ============================================================================
// Scheduled Send Messages
// ============================================================================

#[cfg(feature = "database")]
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ScheduleSendRequest {
    pub user_id: Ulid,
    pub hook: String,
    pub scheduled_time: TimeString,
    pub template_html: String,
    pub subject: String,
    pub data_sets: Vec<String>,
    pub additional_data: Option<Vec<(String, String)>>,
    pub recipients: Option<String>,
    /// Reply-To addresses to apply when the scheduled send is finally queued.
    #[serde(default)]
    pub reply_to: Option<Vec<String>>,
    /// Send without any offer to unsubscribe, as on [`SendEmailRequest`].
    #[serde(default)]
    pub no_unsubscribe: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ScheduleSendResponse {
    pub scheduled_id: Ulid,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CancelScheduledSendRequest {
    pub user_id: Ulid,
    pub hook: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CancelScheduledSendResponse {
    pub cancelled_count: u32,
}

// ============================================================================
// Analytics Messages
// ============================================================================

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct QueueStatusRequest {}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OpenRatesRequest {
    /// How many days back to count mail from.
    pub days: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OpenRatesResponse {
    pub rates: Vec<OpenRate>,
}

/// How often one email has been opened, and unsubscribed from, across
/// everyone it went to.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OpenRate {
    pub label: String,
    pub delivered: u32,
    pub opened: u32,
    /// Unsubscribes counted by the email's sendings; see
    /// `SendingMetrics::unsubscribes`.
    #[serde(default)]
    pub unsubscribed: u32,
}

impl OpenRate {
    pub fn open_percent(&self) -> f64 {
        self.percent_of_delivered(self.opened)
    }

    pub fn unsubscribe_percent(&self) -> f64 {
        self.percent_of_delivered(self.unsubscribed)
    }

    fn percent_of_delivered(&self, count: u32) -> f64 {
        if self.delivered == 0 {
            0.0
        } else {
            100.0 * f64::from(count) / f64::from(self.delivered)
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct QueueStatusResponse {
    pub pending_count: u32,
    pub processing_count: u32,
    pub estimated_completion_seconds: u32, // Based on current rate
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ListSendingsRequest {
    pub page: u32,
    pub per_page: u32,
    pub min_queued: Option<u32>,
    /// Only sendings created at or after this instant. `None` sets no lower
    /// bound.
    ///
    /// Defaulted rather than required so a peer running older code, whose
    /// payload carries neither bound, still deserializes during a rolling
    /// deploy.
    #[serde(default)]
    pub created_from: Option<String>,
    /// Only sendings created strictly before this instant. `None` sets no
    /// upper bound.
    #[serde(default)]
    pub created_to: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ListSendingsResponse {
    pub sendings: Vec<SendingMetrics>,
    pub total: u32,
}

#[cfg(feature = "database")]
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SendingMetrics {
    pub sending_id: Ulid,
    pub created_at: TimeString,
    pub subject: String,
    pub total_queued: u32,
    pub messages_sent: u32,
    pub messages_skipped: u32,
    /// Only kept for a sending addressed to sets of people; see
    /// `opens_by_sending`.
    pub messages_opened: u32,
    /// Whether `messages_opened` is kept for this sending.
    #[serde(default)]
    pub opens_by_sending: bool,
    pub messages_bounced: u32,
    /// Unsubscribes that stopped this sending's mail reaching someone: each
    /// person counts once, however often they follow the link, and only if
    /// the sending was still reaching them.
    pub unsubscribes: u32,
    pub complaints: u32,
    pub skipped_unsubscribed: u32,
    pub skipped_bounced: u32,
    pub skipped_complained: u32,
    pub skipped_unverified: u32,
    pub skipped_opted_out: u32,
    pub skipped_invalid: u32,
    pub send_failed: u32,
    /// Withheld because this process is not the primary server; see
    /// `common::primary`.
    #[serde(default)]
    pub skipped_not_primary: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GetSendingRequest {
    pub sending_id: Ulid,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GetSendingResponse {
    #[cfg(feature = "database")]
    pub metrics: SendingMetrics,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CheckSendabilityRequest {
    pub email_address: String,
}

#[cfg(feature = "database")]
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CheckSendabilityResponse {
    pub can_send: bool,
    pub reason: Option<String>, // If can_send=false: 'bounce', 'complaint', 'unsubscribe'
    pub suppressed_at: Option<TimeString>,
}

// ============================================================================
// Event Messages
// ============================================================================

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BounceEvent {
    pub sending_id: Option<Ulid>,
    pub ses_message_id: Option<String>,
    pub user_id: Option<Ulid>,
    pub email_address: String,
    pub bounce_type: String, // 'permanent', 'temporary', 'undetermined'
    pub details: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ComplaintEvent {
    pub sending_id: Option<Ulid>,
    pub ses_message_id: Option<String>,
    pub user_id: Option<Ulid>,
    pub email_address: String,
    pub complaint_type: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UnsubscribeEvent {
    pub sending_id: Option<Ulid>,
    pub user_id: Option<Ulid>,
    pub email_address: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OpenEvent {
    /// The message's own token, which says nothing about who received it.
    pub token: String,
    pub user_agent: String,
}

// ============================================================================
// Dataset Introspection Messages
// ============================================================================

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ListDatasetsRequest {}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DatasetInfo {
    pub name: String,
    pub label: String,
    pub description: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ListDatasetsResponse {
    pub datasets: Vec<DatasetInfo>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GetDatasetVariablesRequest {
    pub dataset_name: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VariableInfo {
    pub name: String,
    pub description: String,
    pub example: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GetDatasetVariablesResponse {
    pub variables: Vec<VariableInfo>,
}

// ============================================================================
// Stored Email Messages
// ============================================================================

#[cfg(feature = "database")]
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StoredEmail {
    pub stored_email_id: Ulid,
    pub slug: String,
    pub subject: String,
    pub body_delta: String,     // Quill Delta JSON
    pub datasets: Vec<String>,  // Dataset names
    pub reply_to_noreply: bool, // Direct replies to NOREPLY_ADDRESS
    /// Sent without any offer to unsubscribe, as [`SendEmailRequest`]
    /// describes. A setting of the email, so that the trigger it is bound to
    /// and a send from the admin agree.
    #[serde(default)]
    pub no_unsubscribe: bool,
    pub created_at: TimeString,
    pub updated_at: TimeString,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ListStoredEmailsRequest {
    pub page: u32,
    pub per_page: u32,
    pub search: Option<String>,
}

#[cfg(feature = "database")]
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ListStoredEmailsResponse {
    pub emails: Vec<StoredEmail>,
    pub total: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GetStoredEmailRequest {
    pub stored_email_id: Ulid,
}

#[cfg(feature = "database")]
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GetStoredEmailResponse {
    pub email: StoredEmail,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CreateStoredEmailRequest {
    pub slug: String,
    pub subject: String,
    pub body_delta: String,    // Quill Delta JSON
    pub datasets: Vec<String>, // Dataset names
    #[serde(default)]
    pub reply_to_noreply: bool, // Direct replies to NOREPLY_ADDRESS
    #[serde(default)]
    pub no_unsubscribe: bool, // Offer no way to unsubscribe
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CreateStoredEmailResponse {
    pub stored_email_id: Ulid,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UpdateStoredEmailRequest {
    pub stored_email_id: Ulid,
    pub slug: Option<String>,
    pub subject: Option<String>,
    pub body_delta: Option<String>,     // Quill Delta JSON
    pub datasets: Option<Vec<String>>,  // Dataset names
    pub reply_to_noreply: Option<bool>, // Direct replies to NOREPLY_ADDRESS
    #[serde(default)]
    pub no_unsubscribe: Option<bool>, // Offer no way to unsubscribe
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UpdateStoredEmailResponse {
    pub success: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DeleteStoredEmailRequest {
    pub stored_email_id: Ulid,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DeleteStoredEmailResponse {
    pub success: bool,
}

// ============================================================================
// Oneoff Email Messages
// ============================================================================

#[cfg(feature = "database")]
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OneoffEmail {
    pub oneoff_email_id: Ulid,
    pub subject: String,
    pub body_delta: String,     // Quill Delta JSON
    pub datasets: Vec<String>,  // Dataset names
    pub reply_to_noreply: bool, // Direct replies to NOREPLY_ADDRESS
    pub created_at: TimeString,
    pub archived: bool,
    /// The slug of the orrery message template this was copied from.
    pub legacy_slug: Option<String>,

    /// Orrery's id for the message template this is a copy of, kept up to
    /// date with it by the sync; see `common::primary::CopyKeeper`. None for
    /// one made here.
    pub orrery_id: Option<i64>,

    /// Whether orrery sends the template without an Unsubscribe link. A
    /// one-off is sent here as a mailing, which always offers one; a stored
    /// email made from it carries this over.
    pub no_unsubscribe: bool,
}

#[cfg(feature = "database")]
impl OneoffEmail {
    /// Whether this is a copy orrery keeps, whose subject, body and reply-to
    /// the sync overwrites, and which is not to be edited or deleted here.
    /// Its data sets and whether it is archived are hydra's alone.
    pub fn kept_by_orrery(&self) -> bool {
        crate::primary::CopyKeeper::now().orrery_owns(self.orrery_id)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ListOneoffEmailsRequest {
    pub page: u32,
    pub per_page: u32,
    pub include_archived: bool,
}

#[cfg(feature = "database")]
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ListOneoffEmailsResponse {
    pub emails: Vec<OneoffEmail>,
    pub total: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GetOneoffEmailRequest {
    pub oneoff_email_id: Ulid,
}

#[cfg(feature = "database")]
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GetOneoffEmailResponse {
    pub email: OneoffEmail,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CreateOneoffEmailRequest {
    pub subject: String,
    pub body_delta: String,    // Quill Delta JSON
    pub datasets: Vec<String>, // Dataset names
    #[serde(default)]
    pub reply_to_noreply: bool, // Direct replies to NOREPLY_ADDRESS
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CreateOneoffEmailResponse {
    pub oneoff_email_id: Ulid,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UpdateOneoffEmailRequest {
    pub oneoff_email_id: Ulid,
    pub subject: Option<String>,
    pub body_delta: Option<String>,     // Quill Delta JSON
    pub datasets: Option<Vec<String>>,  // Dataset names
    pub reply_to_noreply: Option<bool>, // Direct replies to NOREPLY_ADDRESS
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UpdateOneoffEmailResponse {
    pub success: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DeleteOneoffEmailRequest {
    pub oneoff_email_id: Ulid,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DeleteOneoffEmailResponse {
    pub success: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ArchiveOneoffEmailRequest {
    pub oneoff_email_id: Ulid,
    pub archived: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ArchiveOneoffEmailResponse {
    pub success: bool,
}

// ============================================================================
// Email Trigger Messages
// ============================================================================

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TriggerActionType {
    Immediate,
    Delayed,
}

impl TriggerActionType {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Immediate => "immediate",
            Self::Delayed => "delayed",
        }
    }

    pub fn from_str(s: &str) -> Option<Self> {
        match s {
            "immediate" => Some(Self::Immediate),
            "delayed" => Some(Self::Delayed),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TriggerActionTaken {
    SentImmediately,
    Scheduled,
    CancelledPending,
    NoTrigger,
}

/// Fire a trigger event to potentially send an email
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TriggerEmailRequest {
    pub trigger_name: String,
    pub user_id: Ulid,
    pub additional_data: Option<Vec<(String, String)>>, // Extra merge fields
    /// The address to reach the triggering user at, in place of whatever
    /// their account says about receiving mail. An email that asks its
    /// recipient to confirm an address has to go to that address, and to an
    /// account that is not verified yet -- which a send addressed to the
    /// user would skip.
    #[serde(default)]
    pub address: Option<String>,
    /// When the event happened, for an event that is being replayed rather
    /// than happening now: the sync passes on orrery's history this way.
    ///
    /// A replayed event sends nothing immediately -- orrery sent whatever that
    /// was owed at the time -- and a delayed binding counts its delay from
    /// here, so a send that would already be overdue is not scheduled at all.
    /// None means the event is happening now.
    #[serde(default)]
    pub occurred_at: Option<TimeString>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TriggerEmailResponse {
    pub success: bool,
    pub action_taken: TriggerActionTaken,
}

/// Trigger configuration
#[cfg(feature = "database")]
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TriggerInfo {
    pub trigger_id: Ulid,
    pub trigger_name: String,
    pub stored_email_id: Ulid,
    pub action_type: TriggerActionType,
    pub delay_seconds: Option<i64>,
    /// Events any one of which cancels this binding's pending send for the
    /// user it happens to, and stops one being scheduled afterwards.
    #[serde(default)]
    pub cancellation_trigger_names: Vec<String>,
    pub recipients: Option<String>,
    pub active: bool,
    pub created_at: TimeString,
    pub updated_at: TimeString,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CreateTriggerRequest {
    pub trigger_name: String,
    pub stored_email_id: Ulid,
    pub action_type: TriggerActionType,
    pub delay_seconds: Option<i64>,
    #[serde(default)]
    pub cancellation_trigger_names: Vec<String>,
    pub recipients: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CreateTriggerResponse {
    pub trigger_id: Ulid,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UpdateTriggerRequest {
    pub trigger_id: Ulid,
    pub stored_email_id: Option<Ulid>,
    pub action_type: Option<TriggerActionType>,
    pub delay_seconds: Option<i64>,
    /// Replaces the binding's cancellation events when present.
    #[serde(default)]
    pub cancellation_trigger_names: Option<Vec<String>>,
    pub recipients: Option<String>,
    pub active: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UpdateTriggerResponse {
    pub success: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DeleteTriggerRequest {
    pub trigger_id: Ulid,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DeleteTriggerResponse {
    pub success: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ListTriggersRequest {
    pub active_only: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ListTriggersResponse {
    #[cfg(feature = "database")]
    pub triggers: Vec<TriggerInfo>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GetTriggerRequest {
    pub trigger_id: Ulid,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GetTriggerResponse {
    #[cfg(feature = "database")]
    pub trigger: TriggerInfo,
}
