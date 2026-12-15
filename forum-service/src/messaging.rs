use std::collections::HashSet;

use anyhow::Result;
use async_nats::service::Request;
use common::timestring::TimeString;
use common::{
    message::{
        dashboard::EntitySummary,
        email::EmailRecipient,
        forum::*,
        participants::{ContactedRequest, LastContacted, LastContactedRequest},
        user::{BasicInfo, PROTECTED_SENDER_REFUSAL},
    },
    primary::CopyKeeper,
    service::request as nats_request,
    service::send_email,
    shared::db,
    transaction::Immediate,
};
use ulid::Ulid;

use crate::notice;

/// Minimal HTML escaping for interpolating message content into the staff
/// review email.
pub(crate) fn escape_html(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

/// Email info@scistarter.org that a message is awaiting staff review, with
/// its content and a link to the staff review page. Fired once per new
/// message (a send or a reply); the message is not delivered to its recipient
/// until staff approve it. Best-effort — a failure is logged, not fatal.
async fn notify_reviewers(subject: &str, body: &str, sender_id: &str, recipient_id: &str) {
    let sender = resolve_participant_name(sender_id, NameAudience::Staff)
        .await
        .unwrap_or_else(|| sender_id.to_string());
    let recipient = resolve_participant_name(recipient_id, NameAudience::Staff)
        .await
        .unwrap_or_else(|| recipient_id.to_string());

    let html = format!(
        "<p>A SciStarter message is awaiting staff review before it can be delivered.</p>\
         <p><strong>From:</strong> {}<br><strong>To:</strong> {}<br><strong>Subject:</strong> {}</p>\
         <blockquote>{}</blockquote>\
         <p><a href=\"https://scistarter.org/-admin/messages\">Review pending messages (approve or reject)</a></p>",
        escape_html(&sender),
        escape_html(&recipient),
        escape_html(subject),
        escape_html(body),
    );

    if let Err(e) = send_email(
        vec![EmailRecipient::Email("info@scistarter.org".to_string())],
        format!("Message pending review: {}", subject),
        html,
        Vec::<String>::new(),
        None::<Vec<(String, String)>>,
        None::<Vec<String>>,
    )
    .await
    {
        eprintln!("Failed to send message-review notification: {}", e);
    }
}

/// Like `notify_reviewers`, but for a bulk send: one email covering every copy
/// of the batch that is held (`held` of them) rather than one per recipient.
async fn notify_reviewers_batch(subject: &str, body: &str, sender_id: &str, held: i64) {
    let sender = resolve_participant_name(sender_id, NameAudience::Staff)
        .await
        .unwrap_or_else(|| sender_id.to_string());

    let html = format!(
        "<p>A SciStarter message sent to {} recipients is awaiting staff review before it can be delivered.</p>\
         <p><strong>From:</strong> {}<br><strong>Recipients:</strong> {}<br><strong>Subject:</strong> {}</p>\
         <blockquote>{}</blockquote>\
         <p><a href=\"https://scistarter.org/-admin/messages\">Review pending messages (approve or reject in bulk)</a></p>",
        held,
        escape_html(&sender),
        held,
        escape_html(subject),
        escape_html(body),
    );

    if let Err(e) = send_email(
        vec![EmailRecipient::Email("info@scistarter.org".to_string())],
        format!("Message pending review: {}", subject),
        html,
        Vec::<String>::new(),
        None::<Vec<(String, String)>>,
        None::<Vec<String>>,
    )
    .await
    {
        eprintln!("Failed to send batch message-review notification: {}", e);
    }
}

/// Who is going to read a resolved participant name. The other party to a
/// conversation sees a private user as the private placeholder; the staff
/// review queue sees the real handle, because a moderator cannot judge a
/// message from an anonymous sender.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) enum NameAudience {
    Correspondent,
    Staff,
}

/// Resolve a conversation participant ULID (as a string) to a display
/// name. A participant may be a user (resolved via user-service) or a
/// project/event (resolved via the frontend's entity endpoint), since
/// projects and events are addressable message recipients just like
/// users. Returns `None` only when the ULID is neither — an orphan
/// (deleted account, or bogus id) that callers drop.
pub(crate) async fn resolve_participant_name(
    id_str: &str,
    audience: NameAudience,
) -> Option<String> {
    if let Ok(info) = nats_request::<BasicInfo>("user.basic_info.by_user_id", id_str).await {
        return Some(match audience {
            NameAudience::Correspondent => info.display_handle().to_string(),
            NameAudience::Staff => info.handle,
        });
    }

    if let Ok(Some(entity)) =
        nats_request::<Option<EntitySummary>>("frontend.entity.summary_by_id", id_str).await
    {
        return Some(entity.name);
    }

    None
}

/// Refuse to originate a message from a protected user, wherever the send
/// came from. A project or event sending to its participants is not a user
/// at all, so the lookup fails and the send proceeds — the same reading
/// orrery gives an entity sender.
pub(crate) async fn check_sender_may_send(from_id: Ulid) -> Result<()> {
    if let Ok(info) =
        nats_request::<BasicInfo>("user.basic_info.by_user_id", from_id.to_string()).await
        && !info.may_send_messages()
    {
        return Err(anyhow::anyhow!(PROTECTED_SENDER_REFUSAL));
    }

    Ok(())
}

/// How many recipients one request asks user-service about.
const RECIPIENTS_ASKED: usize = 5000;

/// Which of `recipients` don't accept messages. Nothing is sent to them,
/// whoever it is from and whatever it answers: the setting is the one way an
/// account has of not being written to. Projects and events always accept.
pub(crate) async fn refusing_messages(recipients: &[Ulid]) -> Result<HashSet<Ulid>> {
    let mut refusing = HashSet::new();
    for part in recipients.chunks(RECIPIENTS_ASKED) {
        let found: Vec<Ulid> = nats_request("user.info.refusing_messages", part).await?;
        refusing.extend(found);
    }

    Ok(refusing)
}

/// Make the personal forum (inbox) of the user `user_id_str`, unless it has
/// one.
pub(crate) async fn ensure_personal_forum<'e, E: sqlx::SqliteExecutor<'e>>(
    executor: E,
    user_id_str: &str,
) -> Result<()> {
    // Shares the `inbox-{id}` slug convention with forums::get_personal_forum.
    let slug = format!("inbox-{}", user_id_str);
    let name = format!("Inbox for {}", user_id_str);
    let now = TimeString::now().to_string();

    sqlx::query!(
        r#"INSERT OR IGNORE INTO "forums" ("forum_id", "slug", "name", "description", "created_at", "is_active", "display_order")
           VALUES (?, ?, ?, 'Personal message inbox', ?, 1, 0)"#,
        user_id_str,
        slug,
        name,
        now,
    )
    .execute(executor)
    .await?;

    Ok(())
}

/// Create a fresh direct-message conversation: a topic plus its first post in
/// the recipient's personal inbox, marked seen for the sender. Shared by
/// `send_message` (single recipient), `send_bulk` (one call per recipient) and
/// the People Finder (likewise), each of which sends only to those who accept
/// messages ([`refusing_messages`]).
///
/// Whether the post is delivered at once or held for staff review is decided
/// as for any message ([`NewMessage::insert`]): `pre_approved` lets it
/// through. `batch` ties this copy to the others in a bulk send (`None` for a
/// single send). This helper never notifies reviewers — the caller does that
/// once per message, or once per batch. Returns whether the post was
/// delivered.
pub(crate) async fn create_conversation(
    to_id: Ulid,
    from_id: Ulid,
    subject: &str,
    body: &str,
    reply_ref: Option<&str>,
    pre_approved: bool,
    batch: Option<&str>,
) -> Result<bool> {
    ensure_personal_forum(db(), &to_id.to_string()).await?;

    let topic_id = Ulid::new();
    let post_id = Ulid::new();
    let now_str = TimeString::now().to_string();
    let topic_id_str = topic_id.to_string();
    let post_id_str = post_id.to_string();
    let from_str = from_id.to_string();
    let to_str = to_id.to_string();

    let db = db();

    // Create topic in the recipient's personal forum (forum_id = to_id)
    sqlx::query!(
        r#"INSERT INTO "topics" ("topic_id", "forum_id", "title", "content", "author_id", "created_at", "updated_at", "is_pinned", "is_locked", "is_deleted", "is_flagged")
           VALUES (?, ?, ?, ?, ?, ?, ?, 0, 0, 0, 0)"#,
        topic_id_str,
        to_str,
        subject,
        body,
        from_str,
        now_str,
        now_str,
    )
    .execute(db)
    .await?;

    let delivered = NewMessage {
        post_id: &post_id_str,
        topic_id: &topic_id_str,
        body,
        sender: &from_str,
        recipient: &to_str,
        now: &now_str,
        pre_approved,
        batch,
    }
    .send(db)
    .await?;

    // Store reply_ref if provided (for orrery dedup)
    if let Some(reply_ref) = reply_ref {
        sqlx::query!(
            r#"INSERT OR IGNORE INTO "message_reply_refs" ("topic_id", "reply_ref") VALUES (?, ?)"#,
            topic_id_str,
            reply_ref,
        )
        .execute(db)
        .await?;
    }

    // Mark as seen for the sender
    sqlx::query!(
        r#"INSERT OR REPLACE INTO "message_status" ("user_id", "topic_id", "seen", "discarded") VALUES (?, ?, 1, 0)"#,
        from_str,
        topic_id_str,
    )
    .execute(db)
    .await?;

    Ok(delivered)
}

pub async fn send_message(req: &Request) -> Result<SendOutcome> {
    let msg: SendMessage = flexbuffers::from_slice(&req.message.payload)?;

    check_sender_may_send(msg.from_user_id).await?;

    if refusing_messages(&[msg.to_id]).await?.contains(&msg.to_id) {
        return Ok(SendOutcome::RecipientRefuses);
    }

    let delivered = create_conversation(
        msg.to_id,
        msg.from_user_id,
        &msg.subject,
        &msg.body,
        msg.reply_ref.as_deref(),
        msg.pre_approved,
        None,
    )
    .await?;

    if !delivered {
        notify_reviewers(
            &msg.subject,
            &msg.body,
            &msg.from_user_id.to_string(),
            &msg.to_id.to_string(),
        )
        .await;
    }

    Ok(outcome(delivered))
}

/// What came of a message that was sent, given whether it was `delivered` at
/// once.
fn outcome(delivered: bool) -> SendOutcome {
    if delivered {
        SendOutcome::Delivered
    } else {
        SendOutcome::Held
    }
}

/// Send one message to many recipients as a single batch. Each recipient gets
/// their own private conversation, all sharing one batch id so staff can
/// approve or reject the whole batch together and reviewers are emailed once.
/// Each copy is judged on its own: unless the batch is pre-approved, a copy
/// is held for review unless its recipient has written to the sender. Those
/// who don't accept messages are sent none, and named in the answer. A
/// recipient that fails to be created is skipped rather than failing the
/// whole batch.
pub async fn send_bulk(req: &Request) -> Result<SendBulkResponse> {
    let msg: SendBulkMessage = flexbuffers::from_slice(&req.message.payload)?;

    check_sender_may_send(msg.from_id).await?;

    let refusing = refusing_messages(&msg.to_ids).await?;
    let (refused, to_ids): (Vec<Ulid>, Vec<Ulid>) = msg
        .to_ids
        .iter()
        .partition(|to_id| refusing.contains(to_id));

    let batch = msg.batch.unwrap_or_else(Ulid::new);
    let batch_str = batch.to_string();

    let mut sent: i64 = 0;
    let mut held: i64 = 0;
    for to_id in to_ids {
        match create_conversation(
            to_id,
            msg.from_id,
            &msg.subject,
            &msg.body,
            None,
            msg.pre_approved,
            Some(&batch_str),
        )
        .await
        {
            Ok(delivered) => {
                sent += 1;
                if !delivered {
                    held += 1;
                }
            }
            Err(e) => eprintln!("send_bulk: failed to deliver to {}: {}", to_id, e),
        }
    }

    // One reviewer email for the whole batch, only when some of it needs
    // review.
    if held > 0 {
        notify_reviewers_batch(&msg.subject, &msg.body, &msg.from_id.to_string(), held).await;
    }

    Ok(SendBulkResponse {
        batch,
        sent,
        refused,
    })
}

pub async fn reply_to_message(req: &Request) -> Result<SendOutcome> {
    let msg: ReplyToMessage = flexbuffers::from_slice(&req.message.payload)?;

    // A reply is a message too: being written to does not lift the bar on
    // writing back.
    check_sender_may_send(msg.user_id).await?;

    let post_id = Ulid::new();
    let now = TimeString::now();
    let now_str = now.to_string();
    let topic_id_str = msg.topic_id.to_string();
    let post_id_str = post_id.to_string();
    let user_id_str = msg.user_id.to_string();

    let db = db();

    // Verify topic exists, lives in a personal forum, and the user is a participant
    let topic = sqlx::query!(
        r#"SELECT t."forum_id", t."author_id", t."is_deleted",
                  t."title" as "title!: String", f."slug" as "slug!: String"
           FROM "topics" t
           JOIN "forums" f ON f.forum_id = t.forum_id
           WHERE t."topic_id" = ?"#,
        topic_id_str,
    )
    .fetch_optional(db)
    .await?
    .ok_or_else(|| anyhow::anyhow!("Topic not found"))?;

    if topic.is_deleted == 1 {
        return Err(anyhow::anyhow!("Conversation has been deleted"));
    }

    if !common::message::forum::is_personal_forum_slug(&topic.slug) {
        return Err(anyhow::anyhow!("Not a direct message"));
    }

    // User must be either the forum owner (recipient) or the topic author (sender)
    let forum_owner = topic.forum_id.as_deref().unwrap_or("");
    let topic_author = topic.author_id.as_str();
    if user_id_str != forum_owner && user_id_str != topic_author {
        return Err(anyhow::anyhow!("Not a participant in this conversation"));
    }

    // The other participant: the conversation is between the topic's author
    // and the owner of the inbox it's in, so a reply always goes to the one
    // who didn't write it.
    let other_user = if user_id_str == forum_owner {
        topic_author.to_string()
    } else {
        forum_owner.to_string()
    };

    let other_id: Ulid = other_user.parse()?;
    if refusing_messages(&[other_id]).await?.contains(&other_id) {
        return Ok(SendOutcome::RecipientRefuses);
    }

    let delivered = NewMessage {
        post_id: &post_id_str,
        topic_id: &topic_id_str,
        body: &msg.body,
        sender: &user_id_str,
        recipient: &other_user,
        now: &now_str,
        pre_approved: msg.pre_approved,
        batch: None,
    }
    .send(db)
    .await?;

    // Update topic's updated_at
    sqlx::query!(
        r#"UPDATE "topics" SET "updated_at" = ? WHERE "topic_id" = ?"#,
        now_str,
        topic_id_str,
    )
    .execute(db)
    .await?;

    // Mark as unread for the other participant
    sqlx::query!(
        r#"INSERT INTO "message_status" ("user_id", "topic_id", "seen", "discarded")
           VALUES (?, ?, 0, 0)
           ON CONFLICT("user_id", "topic_id") DO UPDATE SET "seen" = 0"#,
        other_user,
        topic_id_str,
    )
    .execute(db)
    .await?;

    // Mark as seen for the replier
    sqlx::query!(
        r#"INSERT OR REPLACE INTO "message_status" ("user_id", "topic_id", "seen", "discarded") VALUES (?, ?, 1, 0)"#,
        user_id_str,
        topic_id_str,
    )
    .execute(db)
    .await?;

    if !delivered {
        notify_reviewers(&topic.title, &msg.body, &user_id_str, &other_user).await;
    }

    Ok(outcome(delivered))
}

/// A post by `sender` to `recipient` in the conversation `topic_id`: the one
/// that opens it, or a reply.
struct NewMessage<'a> {
    post_id: &'a str,
    topic_id: &'a str,
    body: &'a str,
    sender: &'a str,
    recipient: &'a str,
    now: &'a str,
    /// Sent as a project or event, or a People Finder broadcast staff have
    /// already approved, so delivered without review.
    pre_approved: bool,
    /// The bulk send this is one copy of.
    batch: Option<&'a str>,
}

impl NewMessage<'_> {
    /// Add the post as [`NewMessage::insert`] does, and have its recipient
    /// emailed about it if it is delivered.
    async fn send(&self, pool: &sqlx::SqlitePool) -> Result<bool> {
        let mut tx = Immediate::begin_with_retry(pool, None, None).await?;

        let delivered = self.insert(&mut tx).await?;
        if delivered {
            notice::owe(&mut tx, self.post_id).await?;
        }

        tx.commit().await?;

        if delivered {
            notice::wake();
        }

        Ok(delivered)
    }

    /// Add the post, and say whether it is delivered at once rather than held
    /// for staff review.
    ///
    /// Only a message that opens a correspondence needs review. A message is
    /// delivered when it is pre-approved, or when `recipient` has already
    /// written to `sender` and that message was delivered, in this
    /// conversation or any other between them (the `direct_messages` view
    /// says who each post went to). Whether it answers anything in particular
    /// plays no part. Writing again before being answered, answering a
    /// message still pending or refused, and writing to someone who has never
    /// written back are all held. This is orrery's rule
    /// (`MessageBox.has_heard_from`), so that a member's message fares the
    /// same on either side of the cutover.
    ///
    /// Decided in the insert itself, so a rejection made meanwhile can't be
    /// missed.
    async fn insert<'e, E: sqlx::SqliteExecutor<'e>>(&self, executor: E) -> Result<bool> {
        let approved = sqlx::query_scalar!(
            r#"INSERT INTO "posts" ("post_id", "topic_id", "content", "author_id", "created_at", "is_deleted", "is_flagged", "approved", "batch")
               VALUES (?1, ?2, ?3, ?4, ?5, 0, 0,
                       ?6 OR EXISTS (SELECT 1 FROM "direct_messages"
                                      WHERE "sender_id" = ?7 AND "recipient_id" = ?4
                                        AND "delivered"),
                       ?8)
               RETURNING "approved" as "approved!: bool""#,
            self.post_id,
            self.topic_id,
            self.body,
            self.sender,
            self.now,
            self.pre_approved,
            self.recipient,
            self.batch,
        )
        .fetch_one(executor)
        .await?;

        Ok(approved)
    }
}

pub async fn inbox(req: &Request) -> Result<InboxResponse> {
    let query: InboxQuery = flexbuffers::from_slice(&req.message.payload)?;
    let user_id_str = query.user_id.to_string();
    let limit = query.limit.unwrap_or(25);
    let offset = query.offset.unwrap_or(0);
    // Peek one row beyond the requested page so we can reliably report
    // has_next_page without relying on an after-the-fact COUNT (which
    // can't account for the orphan filter applied in Rust below).
    let fetch_limit = limit + 1;

    let db = db();

    // Ensure personal forum exists
    ensure_personal_forum(db, &query.user_id.to_string()).await?;

    // Get conversations from the user's personal forum (where they are recipient)
    // plus conversations they started in others' personal forums (where they are author)
    let include_discarded: bool = query.include_discarded;

    struct ConvRow {
        topic_id: String,
        title: String,
        forum_id: Option<String>,
        author_id: String,
        updated_at: Option<String>,
        created_at: String,
        seen: i32,
        discarded: i32,
        post_count: i64,
        last_content: Option<String>,
    }

    // Restrict to personal-forum topics so community/general posts that the
    // user happens to have authored don't appear in their inbox. The
    // `inbox-%` slug is the canonical personal-forum marker (see migration
    // that normalizes personal-forum slugs to inbox-).
    //
    // The `seen` flag is computed direction-aware so dots in the UI match
    // what `unread_count` reports:
    //   - read if ms.seen = 1
    //   - read by default for outgoing conversations with no message_status
    //     row (the sender knows what they sent; only flips back to unread
    //     when the recipient replies and reply_to_message sets ms.seen = 0)
    //   - unread otherwise (incoming-never-opened, or seen=0)
    // A post is visible to this viewer only if it is approved by staff, or the
    // viewer wrote it (the sender always sees their own pending message). A
    // conversation appears only if it has at least one such visible post, and
    // its preview/count reflect only visible posts.
    let rows = sqlx::query_as!(
        ConvRow,
        r#"SELECT t.topic_id as "topic_id!: String", t.title as "title!: String",
                  t.forum_id, t.author_id as "author_id!: String",
                  t.updated_at, t.created_at as "created_at!: String",
                  CASE
                    WHEN ms.seen = 1 THEN 1
                    WHEN ms.seen IS NULL AND t.author_id = ? AND t.forum_id <> ? THEN 1
                    ELSE 0
                  END as "seen!: i32",
                  COALESCE(ms.discarded, 0) as "discarded!: i32",
                  (SELECT COUNT(*) FROM posts p WHERE p.topic_id = t.topic_id AND p.is_deleted = 0
                     AND (p.approved = 1 OR p.author_id = ?)) as "post_count!: i64",
                  (SELECT p.content FROM posts p WHERE p.topic_id = t.topic_id AND p.is_deleted = 0
                     AND (p.approved = 1 OR p.author_id = ?)
                     ORDER BY p.created_at DESC LIMIT 1) as last_content
           FROM topics t
           JOIN forums f ON f.forum_id = t.forum_id
           LEFT JOIN message_status ms ON ms.user_id = ? AND ms.topic_id = t.topic_id
           WHERE t.is_deleted = 0
             AND f.slug LIKE 'inbox-%'
             AND (t.forum_id = ? OR t.author_id = ?)
             AND EXISTS (SELECT 1 FROM posts p WHERE p.topic_id = t.topic_id AND p.is_deleted = 0
                           AND (p.approved = 1 OR p.author_id = ?))
             AND (? OR ms.discarded IS NULL OR ms.discarded = 0)
           ORDER BY COALESCE(t.updated_at, t.created_at) DESC
           LIMIT ? OFFSET ?"#,
        user_id_str,
        user_id_str,
        user_id_str,
        user_id_str,
        user_id_str,
        user_id_str,
        user_id_str,
        user_id_str,
        include_discarded,
        fetch_limit,
        offset,
    )
    .fetch_all(db)
    .await?;

    // If we got more rows than the user asked for, there's at least one
    // more page. Either way, slice down to the requested limit before
    // we render the visible page.
    let has_next_page = rows.len() as i64 > limit;
    let rows: Vec<_> = rows.into_iter().take(limit as usize).collect();

    let mut conversations = Vec::new();

    for row in rows {
        let forum_id = row.forum_id.unwrap_or_default();

        // Determine the "other" user in the conversation
        let other_user_id_str = if row.author_id == user_id_str {
            forum_id.clone()
        } else {
            row.author_id.clone()
        };

        // Skip orphaned conversations: if we can't resolve the other
        // participant as a user or an entity (deleted account, or bogus
        // author_id left over from spam before the gating fixes) there's
        // nothing useful to show.
        let Some(other_participant_name) =
            resolve_participant_name(&other_user_id_str, NameAudience::Correspondent).await
        else {
            continue;
        };

        let last_message_at = row.updated_at.unwrap_or(row.created_at);
        let preview = row
            .last_content
            .unwrap_or_default()
            .chars()
            .take(100)
            .collect::<String>();

        conversations.push(ConversationSummary {
            topic_id: row.topic_id.parse().unwrap_or_default(),
            subject: row.title,
            other_user_id: other_user_id_str.parse().unwrap_or_default(),
            other_user_handle: other_participant_name,
            last_message_at: last_message_at
                .try_into()
                .unwrap_or_else(|_| TimeString::now()),
            last_message_preview: preview,
            post_count: row.post_count,
            seen: row.seen != 0,
            discarded: row.discarded != 0,
        });
    }

    Ok(InboxResponse {
        conversations,
        has_next_page,
    })
}

pub async fn mark_read(req: &Request) -> Result<(), anyhow::Error> {
    let msg: MarkMessageRead = flexbuffers::from_slice(&req.message.payload)?;
    let user_id_str = msg.user_id.to_string();
    let topic_id_str = msg.topic_id.to_string();

    sqlx::query!(
        r#"INSERT INTO "message_status" ("user_id", "topic_id", "seen", "discarded")
           VALUES (?, ?, 1, 0)
           ON CONFLICT("user_id", "topic_id") DO UPDATE SET "seen" = 1"#,
        user_id_str,
        topic_id_str,
    )
    .execute(db())
    .await?;

    Ok(())
}

pub async fn discard(req: &Request) -> Result<(), anyhow::Error> {
    let msg: DiscardMessage = flexbuffers::from_slice(&req.message.payload)?;
    let user_id_str = msg.user_id.to_string();
    let topic_id_str = msg.topic_id.to_string();

    sqlx::query!(
        r#"INSERT INTO "message_status" ("user_id", "topic_id", "seen", "discarded")
           VALUES (?, ?, 1, 1)
           ON CONFLICT("user_id", "topic_id") DO UPDATE SET "seen" = 1, "discarded" = 1"#,
        user_id_str,
        topic_id_str,
    )
    .execute(db())
    .await?;

    Ok(())
}

pub async fn unread_count(req: &Request) -> Result<UnreadCountResponse> {
    let msg: UnreadCountRequest = flexbuffers::from_slice(&req.message.payload)?;
    let user_id_str = msg.user_id.to_string();

    // The badge is a true cross-page total: with proper pagination on the
    // inbox, an unread message on page 3 still deserves to be advertised
    // by the badge. The cost is bounded by the SQL row scan (cheap, two
    // columns plus the LEFT JOIN) and one NATS round trip per distinct
    // correspondent across all of the user's unread.
    let rows = sqlx::query!(
        r#"SELECT t.forum_id as "forum_id!: String",
                  t.author_id as "author_id!: String",
                  ms.seen as "seen?: i64"
           FROM topics t
           JOIN forums f ON f.forum_id = t.forum_id
           LEFT JOIN message_status ms ON ms.user_id = ? AND ms.topic_id = t.topic_id
           WHERE t.is_deleted = 0
             AND f.slug LIKE 'inbox-%'
             AND (t.forum_id = ? OR t.author_id = ?)
             AND (ms.discarded IS NULL OR ms.discarded = 0)
             AND ((ms.seen IS NULL AND t.author_id <> ?) OR ms.seen = 0)
             AND EXISTS (SELECT 1 FROM posts p WHERE p.topic_id = t.topic_id
                           AND p.is_deleted = 0 AND p.approved = 1 AND p.author_id <> ?)"#,
        user_id_str,
        user_id_str,
        user_id_str,
        user_id_str,
        user_id_str,
    )
    .fetch_all(db())
    .await
    .unwrap_or_default();

    // Dedupe lookups so a chatty correspondent only costs one NATS round
    // trip even if they account for many unread conversations.
    use std::collections::{HashMap, HashSet};
    let mut other_ids: HashSet<String> = HashSet::new();
    let mut pairs: Vec<(String, String)> = Vec::with_capacity(rows.len());
    for row in rows {
        let other = if row.author_id == user_id_str {
            row.forum_id.clone()
        } else {
            row.author_id.clone()
        };
        other_ids.insert(other);
        pairs.push((row.forum_id, row.author_id));
    }

    let mut resolved: HashMap<String, bool> = HashMap::new();
    for id in &other_ids {
        // A valid correspondent is either a user or an entity (project/event).
        let ok = resolve_participant_name(id, NameAudience::Correspondent)
            .await
            .is_some();
        resolved.insert(id.clone(), ok);
    }

    let count = pairs
        .into_iter()
        .filter(|(forum_id, author_id)| {
            let other = if author_id == &user_id_str {
                forum_id
            } else {
                author_id
            };
            resolved.get(other).copied().unwrap_or(false)
        })
        .count() as i64;

    Ok(UnreadCountResponse { count })
}

/// The distinct correspondents `author_id` has messaged since `since`.
///
/// For each personal-forum topic in which the author has written a post
/// since the cutoff, the "other" participant is reported — `forum_id`
/// (the inbox owner) when the author started the conversation, otherwise
/// the topic author (when the author is replying in their own inbox).
/// The frontend keeps only the project/event ULIDs and counts distinct
/// ones to enforce the "one new project/event per day" limit.
pub async fn recipients_since(req: &Request) -> Result<Vec<Ulid>, anyhow::Error> {
    let query: RecipientsSince = flexbuffers::from_slice(&req.message.payload)?;
    let author_id_str = query.author_id.to_string();
    let since = query.since.to_string();

    // Both participants of each personal-forum topic the author posted in
    // since the cutoff. The "other" side is computed in Rust rather than with
    // a SQL `CASE`: a `query_scalar!` over a CASE expression made rustc
    // pathologically slow to type-check (a ~30-minute compile). Duplicates are
    // fine — the frontend dedupes into a set.
    let rows = sqlx::query!(
        r#"SELECT DISTINCT t.author_id as "author_id!: String",
                  t.forum_id as "forum_id!: String"
           FROM topics t
           JOIN posts p ON p.topic_id = t.topic_id
           JOIN forums f ON f.forum_id = t.forum_id
           WHERE p.author_id = ?
             AND p.created_at >= ?
             AND f.slug LIKE 'inbox-%'
             AND p.is_deleted = 0
             AND t.is_deleted = 0"#,
        author_id_str,
        since,
    )
    .fetch_all(db())
    .await?;

    let mut recipients = Vec::new();
    for row in rows {
        let other = if row.author_id == author_id_str {
            row.forum_id
        } else {
            row.author_id
        };
        if let Ok(id) = other.parse::<Ulid>() {
            recipients.push(id);
        }
    }

    Ok(recipients)
}

/// The staff review queue: every direct message awaiting approval, newest
/// last. A pending message is one whose post is not yet approved and not
/// deleted (rejected), in a personal-forum (DM) topic. Until cutover, a copy
/// of one of orrery's messages is orrery's to review, and isn't listed.
pub async fn pending_list(_req: &Request) -> Result<Vec<ReviewMessageRow>> {
    let orrery_reviews = CopyKeeper::now().orrery_keeps_copies();
    let rows = sqlx::query!(
        r#"SELECT p.post_id as "post_id!: String", p.content as "content!: String",
                  p.author_id as "author_id!: String", p.created_at as "created_at!: String",
                  p.batch as "batch?: String",
                  t.title as "title!: String", t.author_id as "topic_author!: String",
                  t.forum_id as "forum_id!: String"
           FROM posts p
           JOIN topics t ON t.topic_id = p.topic_id
           JOIN forums f ON f.forum_id = t.forum_id
           WHERE p.approved = 0 AND p.is_deleted = 0 AND f.slug LIKE 'inbox-%'
             AND NOT (? AND EXISTS (SELECT 1 FROM orrery_messages om WHERE om.post_id = p.post_id))
           ORDER BY p.created_at ASC
           LIMIT 500"#,
        orrery_reviews,
    )
    .fetch_all(db())
    .await?;

    let mut out = Vec::with_capacity(rows.len());
    for row in rows {
        // The recipient is whichever participant did not author this post.
        let recipient_id = if row.author_id == row.topic_author {
            row.forum_id.clone()
        } else {
            row.topic_author.clone()
        };
        let sender = resolve_participant_name(&row.author_id, NameAudience::Staff)
            .await
            .unwrap_or_else(|| row.author_id.clone());
        let recipient = resolve_participant_name(&recipient_id, NameAudience::Staff)
            .await
            .unwrap_or_else(|| recipient_id.clone());
        let when = TimeString::try_from(row.created_at.clone())
            .map(|t| t.format_display())
            .unwrap_or(row.created_at);
        out.push(ReviewMessageRow {
            post_id: row.post_id.parse().unwrap_or_default(),
            sender,
            recipient,
            subject: row.title,
            body: row.content,
            when,
            batch: row.batch.and_then(|b| b.parse().ok()),
        });
    }

    Ok(out)
}

/// Apply a staff review decision: accept delivers the message (approved = 1),
/// and has its recipient emailed about it, unless it already was delivered
/// or they no longer accept messages; reject drops it (is_deleted = 1, hidden
/// from everyone). Until cutover, a copy of one of orrery's messages is
/// orrery's to review, and is refused.
pub async fn review_message(req: &Request) -> Result<ReviewOutcome> {
    let decision: ReviewMessageDecision = flexbuffers::from_slice(&req.message.payload)?;
    let post_id_str = decision.post_id.to_string();

    if CopyKeeper::now().orrery_keeps_copies() {
        let copied = sqlx::query_scalar!(
            r#"SELECT 1 AS "copied!: i64" FROM "orrery_messages" WHERE "post_id" = ?"#,
            post_id_str,
        )
        .fetch_optional(db())
        .await?;
        if copied.is_some() {
            return Err(anyhow::anyhow!(
                "This message is a copy of one on orrery; review it there."
            ));
        }
    }

    if decision.accept {
        return accept(&post_id_str).await;
    }

    sqlx::query!(
        r#"UPDATE "posts" SET "is_deleted" = 1 WHERE "post_id" = ?"#,
        post_id_str,
    )
    .execute(db())
    .await?;

    Ok(ReviewOutcome::default())
}

/// A message waiting for staff review, and who it is to.
#[derive(Debug, Clone)]
struct Waiting {
    post_id: String,
    recipient_id: String,
}

/// Deliver what is waiting of `reviewed`, a message or a whole bulk send, to
/// those who still accept messages.
async fn accept(reviewed: &str) -> Result<ReviewOutcome> {
    let waiting = waiting(db(), reviewed).await?;
    let recipients = waiting
        .iter()
        .map(|message| Ok(message.recipient_id.parse()?))
        .collect::<Result<Vec<Ulid>>>()?;
    let refusing = refusing_messages(&recipients).await?;

    let (refused, accepted): (Vec<_>, Vec<_>) = waiting
        .into_iter()
        .zip(recipients)
        .partition(|(_, recipient)| refusing.contains(recipient));
    let post_ids = |messages: Vec<(Waiting, Ulid)>| -> Vec<String> {
        messages.into_iter().map(|(m, _)| m.post_id).collect()
    };

    deliver_waiting(db(), &post_ids(accepted), &post_ids(refused)).await
}

/// What is waiting for review of `reviewed`, the id of a message or of a bulk
/// send.
async fn waiting(pool: &sqlx::SqlitePool, reviewed: &str) -> Result<Vec<Waiting>> {
    Ok(sqlx::query_as!(
        Waiting,
        r#"SELECT p."post_id" AS "post_id!: String", m."recipient_id" AS "recipient_id!: String"
           FROM "posts" p
           JOIN "direct_messages" m ON m."post_id" = p."post_id"
           WHERE (p."post_id" = ?1 OR p."batch" = ?1)
             AND p."approved" = 0 AND p."is_deleted" = 0"#,
        reviewed,
    )
    .fetch_all(pool)
    .await?)
}

/// Deliver the messages `accepted` and have their recipients emailed about
/// them, and drop the messages `refused`. One settled meanwhile is left as it
/// is.
async fn deliver_waiting(
    pool: &sqlx::SqlitePool,
    accepted: &[String],
    refused: &[String],
) -> Result<ReviewOutcome> {
    let accepted = serde_json::to_string(accepted)?;
    let refused = serde_json::to_string(refused)?;
    let mut tx = Immediate::begin_with_retry(pool, None, None).await?;

    let delivered = sqlx::query_scalar!(
        r#"UPDATE "posts" SET "approved" = 1
           WHERE "post_id" IN (SELECT "value" FROM json_each(?))
             AND "approved" = 0 AND "is_deleted" = 0
           RETURNING "post_id" AS "post_id!: String""#,
        accepted,
    )
    .fetch_all(&mut tx)
    .await?;
    for post_id in &delivered {
        notice::owe(&mut tx, post_id).await?;
    }

    let refused = sqlx::query!(
        r#"UPDATE "posts" SET "is_deleted" = 1
           WHERE "post_id" IN (SELECT "value" FROM json_each(?))
             AND "approved" = 0 AND "is_deleted" = 0"#,
        refused,
    )
    .execute(&mut tx)
    .await?
    .rows_affected();

    tx.commit().await?;
    notice::wake();

    Ok(ReviewOutcome {
        delivered: delivered.len(),
        refused: refused as usize,
    })
}

/// Apply a staff review decision to a whole bulk-send batch: accept delivers
/// every still-pending copy (approved = 1), and has its recipient emailed
/// about it, unless they no longer accept messages; reject drops them
/// (is_deleted = 1).
/// Only pending, non-deleted copies are touched, so a re-submit or a
/// half-reviewed batch can't un-deliver or resurrect anything.
pub async fn review_batch(req: &Request) -> Result<ReviewOutcome> {
    let decision: ReviewBatchDecision = flexbuffers::from_slice(&req.message.payload)?;
    let batch_str = decision.batch.to_string();

    if decision.accept {
        return accept(&batch_str).await;
    }

    sqlx::query!(
        r#"UPDATE "posts" SET "is_deleted" = 1
           WHERE "batch" = ? AND "approved" = 0 AND "is_deleted" = 0"#,
        batch_str,
    )
    .execute(db())
    .await?;

    Ok(ReviewOutcome::default())
}

/// `forum.messaging.last_contacted`: when `from_id` last wrote to each of
/// `to_ids` -- in a conversation it began in their inbox, or in one they
/// began in its own -- counting only what was delivered.
pub async fn last_contacted(req: &Request) -> Result<Vec<LastContacted>> {
    let request: LastContactedRequest = flexbuffers::from_slice(&req.message.payload)?;
    let from_id = request.from_id.to_string();
    let mut contacted = Vec::new();

    for to_id in request.to_ids {
        let to = to_id.to_string();
        let when = sqlx::query_scalar!(
            r#"SELECT MAX(p."created_at") AS "when: String"
               FROM "direct_messages" m
               JOIN "posts" p ON p."post_id" = m."post_id"
               WHERE m."sender_id" = ?1 AND m."recipient_id" = ?2 AND m."delivered""#,
            from_id,
            to,
        )
        .fetch_one(db())
        .await?;

        if let Some(when) = when {
            contacted.push(LastContacted {
                user_id: to_id,
                when,
            });
        }
    }

    Ok(contacted)
}

/// The most people a page of `forum.messaging.contacted` holds.
const MOST_CONTACTED: u32 = 5000;

/// `forum.messaging.contacted`: a page of everyone `from_id` has written
/// to, with when it last did, as [`last_contacted`] says it: a message
/// delivered to them.
pub async fn contacted(req: &Request) -> Result<Vec<LastContacted>> {
    let request: ContactedRequest = flexbuffers::from_slice(&req.message.payload)?;
    contacted_page(db(), request).await
}

async fn contacted_page(
    pool: &sqlx::SqlitePool,
    request: ContactedRequest,
) -> Result<Vec<LastContacted>> {
    let from_id = request.from_id.to_string();
    let after = request.after.map(|after| after.to_string());
    let limit = request.limit.min(MOST_CONTACTED);

    let rows = sqlx::query!(
        r#"SELECT m."recipient_id" AS "user_id!: String", MAX(p."created_at") AS "when!: String"
           FROM "direct_messages" m
           JOIN "posts" p ON p."post_id" = m."post_id"
           WHERE m."sender_id" = ?1 AND m."delivered"
             AND (?2 IS NULL OR m."recipient_id" > ?2)
           GROUP BY m."recipient_id"
           ORDER BY m."recipient_id"
           LIMIT ?3"#,
        from_id,
        after,
        limit,
    )
    .fetch_all(pool)
    .await?;

    Ok(rows
        .into_iter()
        .filter_map(|row| {
            Some(LastContacted {
                user_id: row.user_id.parse().ok()?,
                when: row.when,
            })
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use assert2::check;
    use sqlx::SqlitePool;

    const MEMBER: &str = "01HZZZZZZZZZZZZZZZZZZZMEMB";
    const OTHER: &str = "01HZZZZZZZZZZZZZZZZZZZ0THR";
    const THIRD: &str = "01HZZZZZZZZZZZZZZZZZZTH1RD";
    const TOPIC: &str = "01HZZZZZZZZZZZZZZZZZZZT0PC";

    async fn migrated() -> SqlitePool {
        let pool = sqlx::sqlite::SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .unwrap();
        sqlx::migrate!().run(&pool).await.unwrap();
        pool
    }

    /// Start the conversation `topic`, by `author`, in the forum `forum`
    /// (made if need be, with the slug given).
    async fn start(pool: &SqlitePool, topic: &str, forum: &str, slug: &str, author: &str) {
        sqlx::query(
            r#"INSERT INTO "forums" ("forum_id", "slug", "name", "description", "created_at", "is_active", "display_order")
               VALUES (?, ?, 'Forum', '', '2026-11-17T00:00:00Z', 1, 0)
               ON CONFLICT DO NOTHING"#,
        )
        .bind(forum)
        .bind(slug)
        .execute(pool)
        .await
        .unwrap();
        sqlx::query(
            r#"INSERT INTO "topics" ("topic_id", "forum_id", "title", "content", "author_id", "created_at", "updated_at", "is_pinned", "is_locked", "is_deleted", "is_flagged")
               VALUES (?, ?, 'Hello', 'Hi', ?, '2026-11-17T00:00:00Z', '2026-11-17T00:00:00Z', 0, 0, 0, 0)"#,
        )
        .bind(topic)
        .bind(forum)
        .bind(author)
        .execute(pool)
        .await
        .unwrap();
    }

    /// A conversation, `TOPIC`, `MEMBER` opened in `OTHER`'s inbox, its first
    /// post approved or not as given.
    async fn conversation(opener_approved: bool) -> SqlitePool {
        let pool = migrated().await;
        start(&pool, TOPIC, OTHER, &format!("inbox-{OTHER}"), MEMBER).await;
        post(&pool, MEMBER, OTHER, false).await;
        sqlx::query(r#"UPDATE "posts" SET "approved" = ?"#)
            .bind(opener_approved)
            .execute(&pool)
            .await
            .unwrap();
        pool
    }

    /// Whether a post by `sender` to `recipient` in `topic` is delivered at
    /// once.
    async fn post_in(
        pool: &SqlitePool,
        topic: &str,
        sender: &str,
        recipient: &str,
        pre_approved: bool,
    ) -> bool {
        NewMessage {
            post_id: &Ulid::new().to_string(),
            topic_id: topic,
            body: "Thanks",
            sender,
            recipient,
            now: "2026-11-17T01:00:00Z",
            pre_approved,
            batch: None,
        }
        .send(pool)
        .await
        .unwrap()
    }

    /// How many of `sender`'s messages their recipients are owed an email
    /// about.
    async fn owed_for(pool: &SqlitePool, sender: &str) -> i64 {
        sqlx::query_scalar(
            r#"SELECT COUNT(*) FROM "delivery_notices" n
               JOIN "posts" p ON p."post_id" = n."post_id"
               WHERE p."author_id" = ?"#,
        )
        .bind(sender)
        .fetch_one(pool)
        .await
        .unwrap()
    }

    /// Whether a post by `sender` to `recipient` in `TOPIC` is delivered at
    /// once.
    async fn post(pool: &SqlitePool, sender: &str, recipient: &str, pre_approved: bool) -> bool {
        post_in(pool, TOPIC, sender, recipient, pre_approved).await
    }

    /// Whether a message opening a new conversation, by `sender` in
    /// `recipient`'s inbox, is delivered at once.
    async fn open(pool: &SqlitePool, sender: &str, recipient: &str) -> bool {
        let topic = Ulid::new().to_string();
        start(
            pool,
            &topic,
            recipient,
            &format!("inbox-{recipient}"),
            sender,
        )
        .await;
        post_in(pool, &topic, sender, recipient, false).await
    }

    /// What accepting what is waiting of `reviewed` does, when every
    /// recipient accepts messages.
    async fn accept_all(pool: &SqlitePool, reviewed: &str) -> ReviewOutcome {
        let waiting = waiting(pool, reviewed).await.unwrap();
        let accepted: Vec<String> = waiting.into_iter().map(|m| m.post_id).collect();
        deliver_waiting(pool, &accepted, &[]).await.unwrap()
    }

    #[tokio::test]
    async fn a_message_delivered_at_once_is_told_of_and_a_held_one_is_not() {
        let pool = conversation(true).await;
        check!(post(&pool, OTHER, MEMBER, false).await);
        check!(owed_for(&pool, OTHER).await == 1);

        check!(!open(&pool, THIRD, MEMBER).await);
        check!(owed_for(&pool, THIRD).await == 0);
    }

    #[tokio::test]
    async fn a_held_message_is_told_of_once_when_it_is_accepted() {
        let pool = conversation(false).await;
        check!(owed_for(&pool, MEMBER).await == 0);
        let held: String = sqlx::query_scalar(r#"SELECT "post_id" FROM "posts""#)
            .fetch_one(&pool)
            .await
            .unwrap();

        check!(accept_all(&pool, &held).await.delivered == 1);
        check!(owed_for(&pool, MEMBER).await == 1);

        // Its notice sent, and the message accepted over again.
        sqlx::query(r#"DELETE FROM "delivery_notices""#)
            .execute(&pool)
            .await
            .unwrap();
        check!(accept_all(&pool, &held).await == ReviewOutcome::default());
        deliver_waiting(&pool, &[held], &[]).await.unwrap();
        check!(owed_for(&pool, MEMBER).await == 0);
    }

    #[tokio::test]
    async fn an_accepted_message_is_dropped_if_its_recipient_now_refuses_them() {
        let pool = conversation(false).await;
        let held: String = sqlx::query_scalar(r#"SELECT "post_id" FROM "posts""#)
            .fetch_one(&pool)
            .await
            .unwrap();
        check!(waiting(&pool, &held).await.unwrap()[0].recipient_id == OTHER);

        let outcome = deliver_waiting(&pool, &[], &[held.clone()]).await.unwrap();
        check!(
            outcome
                == ReviewOutcome {
                    delivered: 0,
                    refused: 1
                }
        );
        check!(owed_for(&pool, MEMBER).await == 0);
        check!(waiting(&pool, &held).await.unwrap().is_empty());

        // Nothing was delivered, so writing back opens a correspondence.
        check!(!post(&pool, OTHER, MEMBER, false).await);
    }

    #[tokio::test]
    async fn accepting_a_batch_tells_of_the_copies_still_waiting() {
        let pool = conversation(true).await;
        let batch = Ulid::new().to_string();
        let mut copies = Vec::new();
        for _ in 0..3 {
            let post_id = Ulid::new().to_string();
            NewMessage {
                post_id: &post_id,
                topic_id: TOPIC,
                body: "Everyone",
                sender: MEMBER,
                recipient: OTHER,
                now: "2026-11-17T01:00:00Z",
                pre_approved: false,
                batch: Some(&batch),
            }
            .send(&pool)
            .await
            .unwrap();
            copies.push(post_id);
        }
        // One copy was refused on its own beforehand.
        sqlx::query(r#"UPDATE "posts" SET "is_deleted" = 1 WHERE "post_id" = ?"#)
            .bind(&copies[0])
            .execute(&pool)
            .await
            .unwrap();

        check!(accept_all(&pool, &batch).await.delivered == 2);
        check!(owed_for(&pool, MEMBER).await == 2);
    }

    #[tokio::test]
    async fn an_answer_to_a_delivered_message_is_delivered() {
        let pool = conversation(true).await;
        check!(post(&pool, OTHER, MEMBER, false).await);
        // And an answer to that answer, which was delivered as one.
        check!(post(&pool, MEMBER, OTHER, false).await);
    }

    #[tokio::test]
    async fn a_follow_up_to_an_unanswered_message_is_held() {
        let pool = conversation(true).await;
        check!(!post(&pool, MEMBER, OTHER, false).await);
        check!(!open(&pool, MEMBER, OTHER).await);
    }

    #[tokio::test]
    async fn a_reply_to_a_message_still_pending_is_held() {
        let pool = conversation(false).await;
        check!(!post(&pool, OTHER, MEMBER, false).await);
        check!(!open(&pool, OTHER, MEMBER).await);
    }

    #[tokio::test]
    async fn a_reply_to_a_rejected_message_is_held() {
        let pool = conversation(true).await;
        sqlx::query(r#"UPDATE "posts" SET "is_deleted" = 1"#)
            .execute(&pool)
            .await
            .unwrap();
        check!(!post(&pool, OTHER, MEMBER, false).await);
        check!(!open(&pool, OTHER, MEMBER).await);
    }

    #[tokio::test]
    async fn a_new_message_to_someone_who_has_written_is_delivered() {
        let pool = conversation(true).await;
        // Not an answer to anything: a conversation of its own.
        check!(open(&pool, OTHER, MEMBER).await);
        // And now each has written to the other, so either may open another.
        check!(open(&pool, MEMBER, OTHER).await);
    }

    #[tokio::test]
    async fn a_message_to_someone_who_has_not_written_is_held() {
        let pool = conversation(true).await;
        check!(!open(&pool, THIRD, MEMBER).await);
        check!(!open(&pool, MEMBER, THIRD).await);
    }

    #[tokio::test]
    async fn an_entitys_send_is_delivered_and_can_be_answered() {
        let pool = conversation(false).await;
        check!(post(&pool, OTHER, MEMBER, true).await);
        check!(post(&pool, MEMBER, OTHER, false).await);
    }

    #[tokio::test]
    async fn a_post_in_a_community_forum_is_not_a_message() {
        let pool = migrated().await;
        start(
            &pool,
            TOPIC,
            "01HZZZZZZZZZZZZZZZZZZGENRL",
            "general",
            MEMBER,
        )
        .await;
        post(&pool, OTHER, MEMBER, true).await;
        check!(!open(&pool, MEMBER, OTHER).await);
    }

    #[tokio::test]
    async fn a_copy_of_orrerys_message_went_to_the_recipient_orrery_names() {
        // The sync can place a copy in its thread's conversation although it
        // went to someone else: here, from THIRD to OTHER, in a conversation
        // between MEMBER and OTHER.
        let pool = conversation(true).await;
        let copy = Ulid::new().to_string();
        NewMessage {
            post_id: &copy,
            topic_id: TOPIC,
            body: "Copy",
            sender: THIRD,
            recipient: OTHER,
            now: "2026-11-17T00:30:00Z",
            pre_approved: true,
            batch: None,
        }
        .insert(&pool)
        .await
        .unwrap();
        sqlx::query(
            r#"INSERT INTO "orrery_messages"
                   ("orrery_id", "post_id", "reply_ref", "parent_reply_ref", "sender_id",
                    "recipient_id", "sent", "seen", "discarded")
               VALUES (1, ?, 'ref-1', NULL, ?, ?, '2026-11-17T00:30:00Z', 0, 0)"#,
        )
        .bind(&copy)
        .bind(THIRD)
        .bind(OTHER)
        .execute(&pool)
        .await
        .unwrap();

        check!(open(&pool, OTHER, THIRD).await);
        check!(!open(&pool, MEMBER, THIRD).await);
    }

    #[tokio::test]
    async fn whoever_was_written_to_is_contacted_once_with_the_last_delivery() {
        // MEMBER opened a conversation in OTHER's inbox, delivered, and
        // OTHER answered; MEMBER then wrote to THIRD, held for review.
        let pool = conversation(true).await;
        post(&pool, OTHER, MEMBER, true).await;
        check!(!open(&pool, MEMBER, THIRD).await);

        let page = |from: &str, after: Option<&str>| ContactedRequest {
            from_id: from.parse().unwrap(),
            after: after.map(|after| after.parse().unwrap()),
            limit: 10,
        };

        let by_member = contacted_page(&pool, page(MEMBER, None)).await.unwrap();
        check!(by_member.len() == 1);
        check!(by_member[0].user_id.to_string() == OTHER);

        let by_other = contacted_page(&pool, page(OTHER, None)).await.unwrap();
        check!(by_other.len() == 1);
        check!(by_other[0].user_id.to_string() == MEMBER);
        check!(by_other[0].when == "2026-11-17T01:00:00Z");

        check!(
            contacted_page(&pool, page(OTHER, Some(MEMBER)))
                .await
                .unwrap()
                .is_empty()
        );
    }
}
