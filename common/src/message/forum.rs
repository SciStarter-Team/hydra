use crate::timestring::TimeString;
use serde::{Deserialize, Serialize};
use ulid::Ulid;

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct CreateTopic {
    pub user_id: Ulid,
    pub forum_id: Ulid,
    pub title: String,
    pub content: String,
    pub category: Option<String>,
    pub tags: Vec<String>,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct CreatePost {
    pub user_id: Ulid,
    pub topic_id: Ulid,
    pub content: String,
    pub parent_post_id: Option<Ulid>,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct TopicInfo {
    pub topic_id: Ulid,
    pub forum_id: Ulid,
    pub title: String,
    pub content: String,
    pub author_id: Ulid,
    pub author_handle: String,
    pub author_is_public: bool,
    pub created_at: TimeString,
    pub updated_at: Option<TimeString>,
    pub category: Option<String>,
    pub tags: Vec<String>,
    pub post_count: i64,
    pub is_pinned: bool,
    pub is_locked: bool,
    pub is_deleted: bool,
    pub is_flagged: bool,
}

impl TopicInfo {
    pub fn paragraphs(&self) -> impl IntoIterator<Item = &str> {
        self.content.split("\n\n")
    }
}

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct PostInfo {
    pub post_id: Ulid,
    pub topic_id: Ulid,
    pub content: String,
    pub author_id: Ulid,
    pub author_handle: String,
    pub author_is_public: bool,
    pub created_at: TimeString,
    pub updated_at: Option<TimeString>,
    pub parent_post_id: Option<Ulid>,
    pub is_deleted: bool,
    pub is_flagged: bool,
    /// Whether this message has cleared the staff review queue. Direct
    /// messages start unapproved and are hidden from the recipient until a
    /// staff member approves them; the sender sees their own unapproved
    /// posts (badged "pending"). Non-DM forum posts are created approved.
    pub approved: bool,
}

impl PostInfo {
    /// Where the message stands with review, as its sender sees it.
    pub fn delivery(&self) -> Delivery {
        Delivery::of(self.approved, self.is_deleted)
    }

    pub fn paragraphs(&self) -> impl IntoIterator<Item = &str> {
        self.content.split("\n\n")
    }
}

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct TopicListQuery {
    pub forum_id: Option<Ulid>,
    pub category: Option<String>,
    pub tags: Vec<String>,
    pub search: Option<String>,
    pub limit: Option<i64>,
    pub offset: Option<i64>,
    pub sort_by: TopicSortBy,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
pub enum TopicSortBy {
    CreatedDesc,
    CreatedAsc,
    UpdatedDesc,
    UpdatedAsc,
    PostCount,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct PostListQuery {
    pub topic_id: Ulid,
    pub limit: Option<i64>,
    pub offset: Option<i64>,
    /// The user viewing the thread. Unapproved (pending-review) posts are
    /// only returned to their own author, so a recipient never sees a message
    /// still awaiting staff review. `None` (no specific viewer) sees only
    /// approved posts.
    pub viewer_id: Option<Ulid>,

    /// Whether the viewer's own messages that review refused are listed
    /// too, as their sender's Sent folder shows them ([`Delivery::Refused`]).
    #[serde(default)]
    pub with_refused: bool,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct ModerationAction {
    pub user_id: Ulid,
    pub target_type: ModerationTarget,
    pub target_id: Ulid,
    pub action: ModerationActionType,
    pub reason: Option<String>,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
pub enum ModerationTarget {
    Topic,
    Post,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
pub enum ModerationActionType {
    Delete,
    Pin,
    Unpin,
    Lock,
    Unlock,
    Flag,
    Unflag,
}

// Forum management messages
#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct ForumInfo {
    pub forum_id: Ulid,
    pub slug: String,
    pub name: String,
    pub description: Option<String>,
    pub created_at: TimeString,
    pub updated_at: Option<TimeString>,
    pub is_active: bool,
    pub display_order: i32,
    pub topic_count: i64,
    pub can_manage: bool,
}

#[derive(Serialize, Deserialize, Debug)]
pub struct CreateForum {
    pub user_id: Ulid,
    pub slug: String,
    pub name: String,
    pub description: Option<String>,
    pub display_order: Option<i32>,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct UpdateForum {
    pub user_id: Ulid,
    pub forum_id: Ulid,
    pub name: Option<String>,
    pub description: Option<String>,
    pub display_order: Option<i32>,
    pub is_active: Option<bool>,
}

#[derive(Serialize, Deserialize, Debug)]
pub struct ForumListQuery {
    pub active_only: Option<bool>,
    pub limit: Option<i64>,
    pub offset: Option<i64>,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct ContentFilterResult {
    pub is_allowed: bool,
    pub flagged_words: Vec<String>,
}

// Forum moderator management messages
#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct AddForumModerator {
    pub requester_id: Ulid,
    pub forum_id: Ulid,
    pub user_id: Ulid,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct RemoveForumModerator {
    pub requester_id: Ulid,
    pub forum_id: Ulid,
    pub user_id: Ulid,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct ForumModeratorInfo {
    pub forum_id: Ulid,
    pub user_id: Ulid,
    pub user_handle: String,
    pub created_at: TimeString,
}

#[derive(Serialize, Deserialize, Debug)]
pub struct GetForumBySlug {
    pub slug: String,
    pub user_id: Option<Ulid>,
}

#[derive(Serialize, Deserialize, Debug)]
pub struct GetForumById {
    pub forum_id: Ulid,
    pub user_id: Option<Ulid>,
}

// Forum category management messages
#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct ForumCategoryInfo {
    pub category_id: Ulid,
    pub forum_id: Ulid,
    pub category_name: String,
    pub is_active: bool,
    pub created_at: TimeString,
    pub updated_at: Option<TimeString>,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct CreateForumCategory {
    pub user_id: Ulid,
    pub forum_id: Ulid,
    pub category_name: String,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct UpdateForumCategory {
    pub user_id: Ulid,
    pub category_id: Ulid,
    pub category_name: Option<String>,
    pub is_active: Option<bool>,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct DeleteForumCategory {
    pub user_id: Ulid,
    pub category_id: Ulid,
}

#[derive(Serialize, Deserialize, Debug)]
pub struct GetForumCategories {
    pub forum_id: Ulid,
    pub active_only: Option<bool>,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct GetCommunityForum {
    pub community_id: Ulid,
    pub community_slug: String,
    pub community_name: String,
    pub user_id: Option<Ulid>,
}

/// Personal forums (the DM inbox backing store) carry the `inbox-{id}`
/// slug convention, where `id` is the recipient's ULID — a user, project,
/// or event (all addressable the same way). They must only be written to
/// via `forum.messaging.*` endpoints, never the generic topic-creation
/// flow — otherwise any authenticated user could spam any inbox by forging
/// the slug field.
pub fn is_personal_forum_slug(slug: &str) -> bool {
    slug.starts_with("inbox-")
}

// ============================================================================
// Messaging (personal forum-based)
// ============================================================================

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct SendMessage {
    pub from_user_id: Ulid,
    /// Recipient ULID — a user, project, or event. Its personal-forum
    /// inbox (`forums.forum_id == to_id`) receives the message.
    pub to_id: Ulid,
    pub subject: String,
    pub body: String,
    pub reply_ref: Option<String>,
    /// When true the message is delivered immediately (`approved = 1`) and
    /// no reviewer is notified — used for trusted, entity-authored messages.
    /// Defaults false, so that an ordinary send is held for staff review
    /// unless its recipient has written to the sender.
    #[serde(default)]
    pub pre_approved: bool,
}

/// What came of a message (`forum.messaging.send`) or a reply
/// (`forum.messaging.reply`).
#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
pub enum SendOutcome {
    /// Delivered at once, being pre-approved or written to someone who has
    /// written to the sender.
    Delivered,
    /// Held for staff review.
    Held,
    /// Not sent, since its recipient doesn't accept messages
    /// (`user.info.refusing_messages`).
    RecipientRefuses,
}

/// Send one message to many recipients as a single batch
/// (`forum.messaging.send_bulk`). Each recipient gets their own private
/// conversation (topic + post), but every copy shares one `batch` id so
/// staff can approve or reject them together and reviewers are emailed once.
/// `pre_approved` delivers immediately without review — used when a
/// project/event messages its own participants (trusted like any
/// entity-authored message). Otherwise each copy is held for review unless
/// its recipient has written to the sender. Nothing is sent to those who
/// don't accept messages, whoever it is from.
///
/// A message to more people than one request can carry is sent in parts,
/// each naming the batch the first was given, so that the copies are still
/// one batch. Reviewers are emailed once for each part with copies held.
#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct SendBulkMessage {
    /// Author ULID — a user or an entity (project/event) sending as itself.
    pub from_id: Ulid,
    pub to_ids: Vec<Ulid>,
    pub subject: String,
    pub body: String,
    #[serde(default)]
    pub pre_approved: bool,
    /// The batch an earlier part of the same message was given; a new one
    /// when this is the first part, or the whole.
    #[serde(default)]
    pub batch: Option<Ulid>,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct SendBulkResponse {
    /// The shared batch id assigned to every copy.
    pub batch: Ulid,
    /// How many recipient copies were actually created.
    pub sent: i64,
    /// Those it wasn't sent to, since they don't accept messages.
    #[serde(default)]
    pub refused: Vec<Ulid>,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct ReplyToMessage {
    pub user_id: Ulid,
    pub topic_id: Ulid,
    pub body: String,
    /// See `SendMessage::pre_approved`. Set when an entity manager replies
    /// *as* the entity, so the reply is delivered without staff review.
    #[serde(default)]
    pub pre_approved: bool,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct InboxQuery {
    pub user_id: Ulid,
    pub include_discarded: bool,
    pub limit: Option<i64>,
    pub offset: Option<i64>,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct InboxResponse {
    pub conversations: Vec<ConversationSummary>,
    /// True if there is at least one more conversation past this page,
    /// detected by peek-ahead. Reliable even when orphan filtering trims
    /// the visible page below `limit`.
    pub has_next_page: bool,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct ConversationSummary {
    pub topic_id: Ulid,
    pub subject: String,
    pub other_user_id: Ulid,
    pub other_user_handle: String,
    pub last_message_at: TimeString,
    pub last_message_preview: String,
    pub post_count: i64,
    pub seen: bool,
    pub discarded: bool,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct MarkMessageRead {
    pub user_id: Ulid,
    pub topic_id: Ulid,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct DiscardMessage {
    pub user_id: Ulid,
    pub topic_id: Ulid,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct UnreadCountRequest {
    pub user_id: Ulid,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct UnreadCountResponse {
    pub count: i64,
}

/// Query for `forum.messaging.recipients_since`. Returns the distinct set
/// of correspondents (the *other* participant ULID) that `author_id` has
/// messaged — via a new conversation or a reply — since `since`. Used to
/// enforce the "one new project/event per day" limit: the frontend keeps
/// only the project/event ULIDs from the result and counts distinct ones.
/// The response is `Vec<Ulid>`.
#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct RecipientsSince {
    pub author_id: Ulid,
    pub since: TimeString,
}

/// One pending direct message in the staff review queue
/// (`forum.messaging.pending_list`). A message is not delivered to its
/// recipient until a staff member approves it.
#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct ReviewMessageRow {
    pub post_id: Ulid,
    pub sender: String,
    pub recipient: String,
    pub subject: String,
    pub body: String,
    pub when: String,
    /// Set when this message is one copy of a bulk send. The review page
    /// groups all rows sharing a `batch` into a single card so staff act on
    /// the whole batch at once; rows with no batch are reviewed individually.
    #[serde(default)]
    pub batch: Option<Ulid>,
}

/// A staff decision on a pending message (`forum.messaging.review`): accept
/// delivers it (approved = 1), unless its recipient has stopped accepting
/// messages since it was sent; reject drops it (is_deleted = 1). Answered
/// with a [`ReviewOutcome`].
#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct ReviewMessageDecision {
    pub post_id: Ulid,
    pub accept: bool,
}

/// A staff decision on a whole batch (`forum.messaging.review_batch`):
/// applies accept/reject to every still-pending post sharing `batch`, so all
/// copies of one bulk send are approved or rejected together. Answered with a
/// [`ReviewOutcome`].
#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct ReviewBatchDecision {
    pub batch: Ulid,
    pub accept: bool,
}

/// What accepting the messages a decision is about did. Both are none when
/// nothing was waiting any more, and when the decision was to reject.
#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ReviewOutcome {
    /// How many were delivered.
    pub delivered: usize,
    /// How many were dropped, since their recipients no longer accept
    /// messages.
    pub refused: usize,
}

/// How many days back a message box's folders list a conversation before
/// it's older, as orrery's `RECENT_DAYS`.
pub const RECENT_DAYS: i64 = 14;

/// Where a direct message stands with SciStarter's review, as its sender
/// sees it, as orrery's `Message.review_status` has it: delivered (approved,
/// or let through without review), waiting, or refused.
#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
pub enum Delivery {
    Delivered,
    Pending,
    Refused,
}

impl Delivery {
    /// A message's, from its post's `approved` and `is_deleted`. Review
    /// refuses a message by deleting it unapproved; one deleted once
    /// delivered was removed, which is no part of its review, and isn't
    /// listed to anyone.
    pub fn of(approved: bool, deleted: bool) -> Delivery {
        match (approved, deleted) {
            (true, _) => Delivery::Delivered,
            (false, false) => Delivery::Pending,
            (false, true) => Delivery::Refused,
        }
    }
}

/// Which of a message box's conversations a folder holds: those in which it
/// was written to, or in which it wrote.
#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
pub enum BoxFolder {
    Received,
    Sent,
}

/// The most conversations `forum.messaging.folder` lists in a page, which
/// keeps a page well within one NATS message.
pub const BOX_FOLDER_PAGE: u32 = 500;

/// `forum.messaging.folder`: a page of the conversations in a folder of the
/// box `box_id` (a project's, say), the latest first; at most
/// [`BOX_FOLDER_PAGE`] of them, whatever `limit` asks for.
#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct BoxFolderQuery {
    pub box_id: Ulid,
    pub folder: BoxFolder,

    /// Every conversation; otherwise only those of the last [`RECENT_DAYS`]
    /// days, and those received and unread.
    pub older: bool,
    pub offset: u32,
    pub limit: u32,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct BoxFolderResponse {
    pub conversations: Vec<BoxConversation>,

    /// Whether more follow this page.
    pub more: bool,

    /// How many conversations the box has received something in that it
    /// hasn't read, in every page.
    pub unread: i64,
}

/// A conversation as a folder lists it: with whom, about what, and when the
/// latest message in the folder's direction went. Whoever reads the folder
/// names the correspondent, as they name people.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
pub struct BoxConversation {
    pub topic_id: Ulid,
    pub correspondent_id: Ulid,
    pub subject: String,

    /// RFC 3339.
    pub when: String,

    /// Whether the box has read it: always, for one it sent.
    pub seen: bool,

    /// Where the latest message in the folder's direction stands with
    /// review: always delivered, for one received.
    pub delivery: Delivery,
}
