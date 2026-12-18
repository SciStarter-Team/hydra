use std::collections::HashSet;

use anyhow::{Error, anyhow};
use common::message::forum::{
    ConversationSummary, DiscardMessage, ForumInfo, GetForumById, InboxQuery, InboxResponse,
    MarkMessageRead, PostInfo, PostListQuery, RecipientsSince, ReplyToMessage, SendMessage,
    SendOutcome, TopicInfo, is_personal_forum_slug,
};
use common::message::user::{BasicInfo, PROTECTED_SENDER_REFUSAL, UserInfo};
use common::service::{request, send as nats_send};
use common::timestring::TimeString;
use poem::{
    IntoResponse, Response, handler,
    session::Session,
    web::{Form, Html, Path, Query, RealIp, Redirect},
};
use sailfish::TemplateOnce;
use serde::Deserialize;
use ulid::Ulid;

use crate::component::compose::{RECIPIENT_REFUSES, refusal};
use crate::component::{Component, Head, StandardLayout};
use crate::dashboard::entity_summary;
use crate::local_time::{TimeFormat, local_time};
use crate::middleware::authorization::Authenticated;

/// Maximum number of distinct projects/events a member may message per day.
const DAILY_ENTITY_LIMIT: usize = 10;

/// Enforce the daily distinct-project/event message limit.
///
/// Returns `Ok(None)` when the user may message `target_entity_id`, or
/// `Ok(Some(message))` when they have already messaged `DAILY_ENTITY_LIMIT`
/// *different* projects/events today. Entities already contacted today can
/// always be messaged again (a conversation continues), and messaging a
/// fellow user never reaches this helper. Mirrors orrery's rule
/// (projects/events are limited; users are not).
async fn daily_entity_limit_block(
    user_id: Ulid,
    target_entity_id: Ulid,
) -> Result<Option<String>, Error> {
    let recipients: Vec<Ulid> = request(
        "forum.messaging.recipients_since",
        RecipientsSince {
            author_id: user_id,
            since: TimeString::start_of_utc_day(),
        },
    )
    .await?;

    let recipient_ids: Vec<String> = recipients.iter().map(|id| id.to_string()).collect();
    let messaged_today: HashSet<Ulid> = entity_summary::lookup_batch(&recipient_ids)
        .await?
        .into_iter()
        .map(|summary| summary.id)
        .collect();

    if messaged_today.contains(&target_entity_id) || messaged_today.len() < DAILY_ENTITY_LIMIT {
        Ok(None)
    } else {
        Ok(Some(
            "You can only message 10 different projects per day. You've reached \
             today's limit — you can keep replying to projects you've already \
             contacted, but please wait until tomorrow to contact new ones."
                .to_string(),
        ))
    }
}

/// Render a message-limit rejection as an HTMX-swappable fragment.
fn limit_error_fragment(message: &str) -> Response {
    Html(format!("<p class=\"text-sm text-red-600\">{message}</p>")).into_response()
}

/// The confirmation shown after a message is accepted for delivery. Every
/// message is held for staff review before it reaches its recipient, so we
/// tell the sender that — and warn that spam gets their account flagged.
pub fn pending_review_fragment() -> Response {
    Html(
        "<div class=\"ss-card !p-4 text-sm\">\
           <p class=\"font-semibold text-primary-dark\">Your message is pending review.</p>\
           <p class=\"mt-1 text-gray-600\">If we detect spam, your account will be flagged and potentially blocked.</p>\
         </div>"
            .to_string(),
    )
    .into_response()
}

/// Confirmation shown when a message is delivered immediately with no review —
/// a member writing to someone who has written to them, or a trusted,
/// entity-authored send (a manager replying or broadcasting as the project). `message` is the already-escaped/plain confirmation text.
pub fn sent_fragment(message: &str) -> Response {
    Html(format!(
        "<div class=\"ss-card !p-4 text-sm\">\
           <p class=\"font-semibold text-primary-dark\">{message}</p>\
         </div>"
    ))
    .into_response()
}

#[derive(Debug, Deserialize)]
pub struct InboxPageQuery {
    #[serde(default)]
    pub page: Option<i64>,
}

const INBOX_PAGE_SIZE: i64 = 25;

#[handler]
pub async fn page(
    _session: &Session,
    RealIp(_client_ip): RealIp,
    Authenticated(user_info): Authenticated,
    Query(q): Query<InboxPageQuery>,
) -> Result<Response, Error> {
    let user_info = user_info.ok_or_else(|| anyhow!("Login required"))?;

    let page = q.page.unwrap_or(0).max(0);
    let offset = page * INBOX_PAGE_SIZE;

    let inbox: InboxResponse = request(
        "forum.messaging.inbox",
        InboxQuery {
            user_id: user_info.user_id,
            include_discarded: false,
            limit: Some(INBOX_PAGE_SIZE),
            offset: Some(offset),
        },
    )
    .await?;

    // Classify the correspondents so conversations with a project/event
    // render as an entity (name, no "@") rather than assuming a member handle.
    let other_ids: Vec<String> = inbox
        .conversations
        .iter()
        .map(|c| c.other_user_id.to_string())
        .collect();
    let entity_ids: HashSet<Ulid> = entity_summary::lookup_batch(&other_ids)
        .await?
        .into_iter()
        .map(|summary| summary.id)
        .collect();

    let conversations: Vec<ConversationModel> = inbox
        .conversations
        .into_iter()
        .map(|conv| {
            let is_entity = entity_ids.contains(&conv.other_user_id);
            ConversationModel {
                is_entity,
                ..ConversationModel::from(conv)
            }
        })
        .collect();

    let content = InboxContent {
        conversations,
        page,
        has_prev_page: page > 0,
        has_next_page: inbox.has_next_page,
    };

    let layout = StandardLayout::new("/dashboard/messages", content)
        .prepare(Some(user_info))
        .await?;

    InboxPage {
        head: Head::default().prepare(None).await?,
        layout,
    }
    .into_response(None)
    .await
}

#[derive(Debug, Deserialize)]
pub struct ComposeQuery {
    pub to: String,
}

#[handler]
pub async fn compose(
    Authenticated(user_info): Authenticated,
    Query(q): Query<ComposeQuery>,
) -> Result<Response, Error> {
    let _ = user_info.ok_or_else(|| anyhow!("Login required"))?;
    let target_id: Ulid =
        q.to.parse()
            .map_err(|err| anyhow!("Invalid recipient: {}", err))?;

    let target: BasicInfo = request("user.basic_info.by_user_id", target_id.to_string()).await?;

    let html = ComposeFragment {
        target_user_id: target_id,
        target_handle: target.display_handle().to_string(),
    }
    .render_once()?;

    Ok(Html(html).into_response())
}

#[derive(Debug, Deserialize)]
pub struct SendForm {
    pub to: String,
    pub subject: String,
    pub body: String,
}

/// What came of a member's message, as orrery's `send_message` says it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Sent {
    /// It reached its recipient.
    Delivered,
    /// It waits for staff review.
    Held,
    /// It wasn't sent, for this reason.
    Refused(String),
}

impl Sent {
    /// What the sender is told: that it's sent, or held, or why it isn't.
    pub fn said(self) -> Result<String, String> {
        match self {
            Sent::Delivered => Ok("Your message has been sent.".to_string()),
            Sent::Held => Ok(format!("Your message is pending review. {SPAM_WARNING}")),
            Sent::Refused(problem) => Err(problem),
        }
    }
}

impl From<SendOutcome> for Sent {
    fn from(outcome: SendOutcome) -> Sent {
        match outcome {
            SendOutcome::Delivered => Sent::Delivered,
            SendOutcome::Held => Sent::Held,
            SendOutcome::RecipientRefuses => Sent::Refused(RECIPIENT_REFUSES.to_string()),
        }
    }
}

/// What a member whose message waits for review is warned of, as orrery
/// warns them.
const SPAM_WARNING: &str =
    "If we detect spam, your account will be flagged and potentially blocked.";

/// Sends `user`'s message to `to`, a member or a project's or an event's
/// message box, as orrery's `send_message` does: a subject and a body are
/// required, a protected account may not write, a member may write to at most
/// [`DAILY_ENTITY_LIMIT`] different projects and events a day, and nothing is
/// sent to a member who doesn't accept messages.
pub async fn send_message(
    user: &BasicInfo,
    to: Ulid,
    subject: String,
    body: String,
) -> Result<Sent, Error> {
    if let Some(problem) = refusal(Some(&subject), &body) {
        return Ok(Sent::Refused(problem.to_string()));
    }

    // forum-service refuses this too; saying so here turns a delivery error
    // into an explanation the sender can read.
    if !user.may_send_messages() {
        return Ok(Sent::Refused(PROTECTED_SENDER_REFUSAL.to_string()));
    }

    // Messaging a project/event is subject to the daily limit; messaging a
    // fellow user is not. Classify the recipient locally.
    if let Some(entity) = entity_summary::lookup_batch(&[to.to_string()])
        .await?
        .into_iter()
        .next()
    {
        if let Some(message) = daily_entity_limit_block(user.user_id, entity.id).await? {
            return Ok(Sent::Refused(message));
        }
    }

    let outcome: SendOutcome = request(
        "forum.messaging.send",
        SendMessage {
            from_user_id: user.user_id,
            to_id: to,
            subject,
            body,
            reply_ref: None,
            // A member's message is delivered at once only to someone who has
            // written to them; forum-service decides.
            pre_approved: false,
        },
    )
    .await?;

    Ok(outcome.into())
}

#[handler]
pub async fn send(
    Authenticated(user_info): Authenticated,
    Form(form): Form<SendForm>,
) -> Result<Response, Error> {
    let user_info = user_info.ok_or_else(|| anyhow!("Login required"))?;
    let to_id: Ulid = form
        .to
        .parse()
        .map_err(|err| anyhow!("Invalid recipient: {}", err))?;

    // Tell the sender whether it went, or waits for staff review, or why it
    // isn't sent.
    Ok(
        match send_message(&user_info, to_id, form.subject, form.body).await? {
            Sent::Delivered => sent_fragment("Your message has been sent."),
            Sent::Held => pending_review_fragment(),
            Sent::Refused(problem) => limit_error_fragment(&problem),
        },
    )
}

#[derive(Debug, Deserialize)]
pub struct ThreadQuery {
    #[serde(default)]
    pub from: Option<i64>,
}

#[handler]
pub async fn thread(
    Authenticated(user_info): Authenticated,
    Path(topic_id): Path<String>,
    Query(q): Query<ThreadQuery>,
) -> Result<Response, Error> {
    let user_info = user_info.ok_or_else(|| anyhow!("Login required"))?;
    let topic_ulid: Ulid = topic_id
        .parse()
        .map_err(|err| anyhow!("Invalid topic id: {}", err))?;

    let topic: TopicInfo = request("forum.topics.get", topic_id.clone()).await?;

    // Reject topics that aren't in a personal forum: this view assumes
    // forum_id is the recipient's user_id (used below to identify the
    // "other" participant). A community-forum topic that the user happens
    // to have authored would otherwise be reachable here.
    let forum: ForumInfo = request(
        "forum.management.get_by_id",
        GetForumById {
            forum_id: topic.forum_id,
            user_id: Some(user_info.user_id),
        },
    )
    .await?;
    if !is_personal_forum_slug(&forum.slug) {
        return Err(anyhow!("Not a direct message"));
    }

    if topic.author_id != user_info.user_id && topic.forum_id != user_info.user_id {
        return Err(anyhow!("You are not a participant in this conversation"));
    }

    let posts: Vec<PostInfo> = request(
        "forum.posts.list",
        PostListQuery {
            topic_id: topic_ulid,
            limit: Some(200),
            offset: Some(0),
            // The viewer sees approved posts plus their own pending ones.
            viewer_id: Some(user_info.user_id),
            with_refused: false,
        },
    )
    .await?;

    // An agent (crate::agent) only looks.
    if !user_info.is_agent() {
        nats_send(
            "forum.messaging.read",
            MarkMessageRead {
                user_id: user_info.user_id,
                topic_id: topic_ulid,
            },
        )
        .await?;
    }

    let post_models: Vec<PostModel> = posts
        .into_iter()
        .map(|p| PostModel {
            is_self: p.author_id == user_info.user_id,
            author_id: p.author_id,
            author_handle: p.author_handle,
            paragraphs: p.content.split("\n\n").map(|s| s.to_string()).collect(),
            created_at: p.created_at.to_string(),
            approved: p.approved,
        })
        .collect();

    let other_user_id = if topic.author_id == user_info.user_id {
        topic.forum_id
    } else {
        topic.author_id
    };

    // The other participant is a user (profile link) or a project/event
    // (entity-page link). Resolve which so the thread links correctly — a
    // conversation with a project must not link to a nonexistent profile.
    let (other_user_handle, other_link, other_is_entity) =
        match entity_summary::lookup_batch(&[other_user_id.to_string()])
            .await?
            .into_iter()
            .next()
        {
            Some(entity) => {
                let link = entity_summary::entity_link(&entity);
                (entity.name, link, true)
            }
            None => {
                let handle =
                    request::<BasicInfo>("user.basic_info.by_user_id", other_user_id.to_string())
                        .await
                        .map(|info| info.display_handle().to_string())
                        .unwrap_or_else(|_| "Unknown".to_string());
                (handle, format!("/profile/{}", other_user_id), false)
            }
        };

    let content = ThreadContent {
        topic_id: topic_ulid,
        subject: topic.title,
        other_user_handle,
        other_link,
        other_is_entity,
        posts: post_models,
        from_page: q.from.unwrap_or(0).max(0),
    };

    let layout = StandardLayout::new("/dashboard/messages", content)
        .prepare(Some(user_info))
        .await?;

    ThreadPage {
        head: Head::default().prepare(None).await?,
        layout,
    }
    .into_response(None)
    .await
}

#[derive(Debug, Deserialize)]
pub struct ReplyForm {
    pub body: String,
}

#[handler]
pub async fn reply(
    Authenticated(user_info): Authenticated,
    Path(topic_id): Path<String>,
    Form(form): Form<ReplyForm>,
) -> Result<Response, Error> {
    let user_info = user_info.ok_or_else(|| anyhow!("Login required"))?;
    let topic_ulid: Ulid = topic_id
        .parse()
        .map_err(|err| anyhow!("Invalid topic id: {}", err))?;

    if let Some(problem) = refusal(None, &form.body) {
        return Ok(limit_error_fragment(problem));
    }

    // Being written to does not lift a protected user's bar on writing back.
    if !user_info.may_send_messages() {
        return Ok(limit_error_fragment(PROTECTED_SENDER_REFUSAL));
    }

    // A reply a user sends *to* a project/event counts toward the daily limit
    // (the same project can always be continued; a different one can't).
    // The other participant is the conversation's non-author side.
    let topic: TopicInfo = request("forum.topics.get", topic_id.clone()).await?;
    let other_participant = if topic.author_id == user_info.user_id {
        topic.forum_id
    } else {
        topic.author_id
    };
    if let Some(entity) = entity_summary::lookup_batch(&[other_participant.to_string()])
        .await?
        .into_iter()
        .next()
    {
        if let Some(message) = daily_entity_limit_block(user_info.user_id, entity.id).await? {
            return Ok(limit_error_fragment(&message));
        }
    }

    let outcome: SendOutcome = request(
        "forum.messaging.reply",
        ReplyToMessage {
            user_id: user_info.user_id,
            topic_id: topic_ulid,
            body: form.body,
            // A member's reply is delivered at once only to someone who has
            // written to them; forum-service decides.
            pre_approved: false,
        },
    )
    .await?;

    // Tell the sender whether it went, or waits for staff review, or why it
    // isn't sent. (The reply form posts via HTMX, so this renders inline.)
    Ok(match outcome.into() {
        Sent::Delivered => sent_fragment("Your reply has been sent."),
        Sent::Held => pending_review_fragment(),
        Sent::Refused(problem) => limit_error_fragment(&problem),
    })
}

#[handler]
pub async fn discard(
    Authenticated(user_info): Authenticated,
    Path(topic_id): Path<String>,
) -> Result<Response, Error> {
    let user_info = user_info.ok_or_else(|| anyhow!("Login required"))?;
    let topic_ulid: Ulid = topic_id
        .parse()
        .map_err(|err| anyhow!("Invalid topic id: {}", err))?;

    nats_send(
        "forum.messaging.discard",
        DiscardMessage {
            user_id: user_info.user_id,
            topic_id: topic_ulid,
        },
    )
    .await?;

    Ok(Redirect::see_other("/dashboard/messages").into_response())
}

pub struct ConversationModel {
    pub topic_id: Ulid,
    pub subject: String,
    pub other_user_id: Ulid,
    pub other_user_handle: String,
    /// True when the correspondent is a project/event rather than a member,
    /// so the personal inbox can label it by name (no "@") instead of a handle.
    pub is_entity: bool,
    pub last_message_at: String,
    pub last_message_preview: String,
    pub post_count: i64,
    pub seen: bool,
}

impl From<ConversationSummary> for ConversationModel {
    fn from(c: ConversationSummary) -> Self {
        ConversationModel {
            topic_id: c.topic_id,
            subject: c.subject,
            other_user_id: c.other_user_id,
            other_user_handle: c.other_user_handle,
            is_entity: false,
            last_message_at: c.last_message_at.to_string(),
            last_message_preview: c.last_message_preview,
            post_count: c.post_count,
            seen: c.seen,
        }
    }
}

pub struct PostModel {
    pub is_self: bool,
    pub author_id: Ulid,
    pub author_handle: String,
    pub paragraphs: Vec<String>,
    pub created_at: String,
    /// False while this message is awaiting staff review. Only ever surfaced
    /// on the author's own messages (the recipient never receives an
    /// unapproved post), rendered as a "pending approval" badge.
    pub approved: bool,
}

#[derive(TemplateOnce)]
#[template(path = "dashboard/messages.stpl.html")]
struct InboxPage {
    head: <Head as Component>::Prepared,
    layout: <StandardLayout<InboxContent> as Component>::Prepared,
}

#[derive(TemplateOnce)]
#[template(path = "dashboard/messages_content.stpl.html")]
struct InboxContent {
    conversations: Vec<ConversationModel>,
    page: i64,
    has_prev_page: bool,
    has_next_page: bool,
}

#[derive(TemplateOnce)]
#[template(path = "dashboard/messages_thread.stpl.html")]
struct ThreadPage {
    head: <Head as Component>::Prepared,
    layout: <StandardLayout<ThreadContent> as Component>::Prepared,
}

#[derive(TemplateOnce)]
#[template(path = "dashboard/messages_thread_content.stpl.html")]
struct ThreadContent {
    topic_id: Ulid,
    subject: String,
    other_user_handle: String,
    /// Link to the correspondent — a member profile or a project/event page.
    other_link: String,
    /// True when the correspondent is a project/event (label by name, no "@").
    other_is_entity: bool,
    posts: Vec<PostModel>,
    /// The inbox page the user was on when they clicked into this thread,
    /// so the back link returns them there. 0 means "first page".
    from_page: i64,
}

#[derive(TemplateOnce)]
#[template(path = "dashboard/_partials/compose_form.stpl.html")]
struct ComposeFragment {
    target_user_id: Ulid,
    target_handle: String,
}

#[cfg(test)]
mod tests {
    use assert2::check;

    use super::*;

    #[test]
    fn the_sender_is_told_what_came_of_a_message_in_orrerys_words() {
        check!(Sent::Delivered.said() == Ok("Your message has been sent.".to_string()));
        check!(
            Sent::Held.said()
                == Ok(
                    "Your message is pending review. If we detect spam, your account will be \
                       flagged and potentially blocked."
                        .to_string()
                )
        );
        check!(
            Sent::Refused("A subject is required".into()).said()
                == Err("A subject is required".to_string())
        );
    }
}
