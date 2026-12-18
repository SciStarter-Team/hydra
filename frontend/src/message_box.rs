//! A project's or an event's message box, as its editors read it: orrery's
//! Messages tab. Its Inbox and Sent folders list its conversations, the
//! latest first; a conversation is read in full, which reads it for the
//! project, whose editors share its box; and each is answered as the
//! project (or event).
//!
//! A box is its owner's personal forum, and a conversation a topic in it or
//! in its correspondent's ([`common::message::forum::BoxFolder`]), so a row
//! is a conversation rather than a message, as orrery's is. A folder lists
//! them a page at a time, where orrery lists all of a folder's messages at
//! once. The tab is a project's, under its address and framed by its tabs; an event's has
//! the same pages under its own address, without them.

use std::{collections::HashMap, sync::Arc};

use anyhow::Error;
use common::{
    message::{
        forum::{
            BoxConversation, BoxFolder, BoxFolderQuery, BoxFolderResponse, Delivery,
            MarkMessageRead, PostInfo, PostListQuery, RECENT_DAYS, ReplyToMessage, SendOutcome,
            TopicInfo,
        },
        user::{BasicInfo, UserInfo},
    },
    service::{request, send},
};
use jiff::Timestamp;
use poem::{
    IntoResponse, Response, handler,
    http::StatusCode,
    web::{Form, Html, Path, Query},
};
use sailfish::TemplateOnce;
use serde::Deserialize;
use ulid::Ulid;

use crate::{
    component::{
        Head,
        compose::{Compose, Written},
    },
    dashboard::{entity_summary, messages::Sent},
    entity::EntityKind,
    middleware::authorization::Authenticated,
    profile::{PublicName, public_names},
    project::editor_nav::{EditorFrame, EditorPage, Gate, gate_kind},
};

pub mod recipients;

/// How many conversations a folder lists to a page.
const PAGE_SIZE: u32 = 50;

/// How many messages of a conversation are asked for at once: as many as
/// forum-service gives at once.
const POSTS_AT_ONCE: i64 = 100;

/// The lists a box's conversations are in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Folder {
    Inbox,
    Sent,
}

impl Folder {
    const ALL: [Folder; 2] = [Folder::Inbox, Folder::Sent];

    fn label(self) -> &'static str {
        match self {
            Folder::Inbox => "Inbox",
            Folder::Sent => "Sent",
        }
    }

    fn of_box(self) -> BoxFolder {
        match self {
            Folder::Inbox => BoxFolder::Received,
            Folder::Sent => BoxFolder::Sent,
        }
    }
}

/// The project or event whose box it is.
#[derive(Clone)]
struct Owner {
    kind: EntityKind,
    slug: String,
    id: Ulid,
    name: String,
}

impl Owner {
    /// The owner of the box at `here`, the `kind` whose slug is `slug`, if
    /// `user_info` may read it; otherwise how the request is answered.
    async fn of(
        kind: EntityKind,
        slug: String,
        here: &str,
        user_info: Option<Arc<BasicInfo>>,
    ) -> Result<Result<(Owner, Arc<BasicInfo>), Response>, Error> {
        let (user, id) = match gate_kind(kind, &slug, here, user_info).await? {
            Gate::Open { user, target } => (user, target),
            Gate::Closed(response) => return Ok(Err(response)),
        };
        let Some(summary) = entity_summary::lookup_batch(&[id.to_string()])
            .await?
            .into_iter()
            .next()
        else {
            return Ok(Err(StatusCode::NOT_FOUND.into_response()));
        };
        Ok(Ok((
            Owner {
                kind,
                slug,
                id,
                name: summary.name,
            },
            user,
        )))
    }

    /// Where its box's folder `folder` is.
    fn path(&self, folder: Folder) -> String {
        path(self.kind, &self.slug, folder)
    }

    fn conversation_path(&self, topic_id: Ulid) -> String {
        conversation_path(self.kind, &self.slug, topic_id)
    }

    fn title(&self) -> &'static str {
        match self.kind {
            EntityKind::Event => "Event Messages",
            _ => "Project Messages",
        }
    }

    /// Who a reply is written as.
    fn noun(&self) -> &'static str {
        match self.kind {
            EntityKind::Event => "event",
            _ => "project",
        }
    }

    /// `content` as one of its box's pages, at `here`, for `user`.
    async fn respond<C: TemplateOnce>(
        self,
        content: C,
        here: String,
        user: Arc<BasicInfo>,
    ) -> Result<Response, Error> {
        let title = self.title();
        let frame = match self.kind {
            EntityKind::Event => EditorFrame::of_event(&self.slug, title, self.name, content),
            _ => {
                EditorFrame::of(
                    &self.slug,
                    self.id,
                    EditorPage::Messages,
                    title,
                    self.name,
                    content,
                )
                .await
            }
        };
        frame.respond(here, Head::default(), user).await
    }
}

/// Where the Inbox is of the project or event whose page is at `page`.
pub fn inbox_from_page(page: &str) -> String {
    format!("{page}/messages")
}

/// Where the folder `folder` is of the box of the `kind` whose slug is
/// `slug`.
pub fn path(kind: EntityKind, slug: &str, folder: Folder) -> String {
    let messages = inbox_from_page(&kind.path(slug));
    match folder {
        Folder::Inbox => messages,
        Folder::Sent => format!("{messages}/sent"),
    }
}

/// Where the conversation `topic_id` is in the box of the `kind` whose
/// slug is `slug`.
pub fn conversation_path(kind: EntityKind, slug: &str, topic_id: Ulid) -> String {
    format!("{}/{topic_id}", path(kind, slug, Folder::Inbox))
}

/// Which of a folder's conversations are listed.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct Listing {
    /// Every one; otherwise those of the last [`RECENT_DAYS`] days, and
    /// those received and unread.
    older: bool,

    /// From 1.
    #[serde(deserialize_with = "common::serde_utils::deserialize_empty_string_as_none")]
    page: Option<u32>,
}

impl Listing {
    /// From 0.
    fn page(&self) -> u32 {
        self.page.unwrap_or(1).max(1) - 1
    }

    /// Where the page `index` (from 0) of the folder at `base` is, as
    /// listed.
    fn url(&self, base: &str, index: u32) -> String {
        let mut query = url::form_urlencoded::Serializer::new(String::new());
        if self.older {
            query.append_pair("older", "true");
        }
        if index > 0 {
            query.append_pair("page", &(index + 1).to_string());
        }
        let query = query.finish();
        if query.is_empty() {
            base.to_owned()
        } else {
            format!("{base}?{query}")
        }
    }

    /// Every conversation, from the first page.
    fn older() -> Listing {
        Listing {
            older: true,
            page: None,
        }
    }
}

/// A folder's conversations, the latest first, each with its correspondent.
#[derive(TemplateOnce)]
#[template(path = "pages/message_box_list.stpl.html")]
struct FolderList {
    owner: Owner,
    folder: Folder,
    listing: Listing,
    conversations: Vec<(BoxConversation, Correspondent)>,
    more: bool,
    unread: i64,
}

async fn list(
    kind: EntityKind,
    slug: String,
    folder: Folder,
    listing: Listing,
    user_info: Option<Arc<BasicInfo>>,
) -> Result<Response, Error> {
    let here = listing.url(&path(kind, &slug, folder), listing.page());
    let (owner, user) = match Owner::of(kind, slug, &here, user_info).await? {
        Ok(found) => found,
        Err(response) => return Ok(response),
    };

    let found: BoxFolderResponse = request(
        "forum.messaging.folder",
        BoxFolderQuery {
            box_id: owner.id,
            folder: folder.of_box(),
            older: listing.older,
            offset: listing.page() * PAGE_SIZE,
            limit: PAGE_SIZE,
        },
    )
    .await?;
    let conversations = found.conversations;

    let ids: Vec<Ulid> = conversations
        .iter()
        .map(|conversation| conversation.correspondent_id)
        .collect();
    let correspondents = Correspondent::all(&ids).await?;
    let conversations = conversations
        .into_iter()
        .map(|conversation| {
            let correspondent = correspondents
                .get(&conversation.correspondent_id)
                .cloned()
                .unwrap_or_else(Correspondent::deleted);
            (conversation, correspondent)
        })
        .collect();

    let list = FolderList {
        owner: owner.clone(),
        folder,
        listing,
        conversations,
        more: found.more,
        unread: found.unread,
    };
    owner.respond(list, here, user).await
}

/// Someone a box writes to and hears from, as a conversation names them:
/// an account by its public name, linked to its profile if that's public;
/// a project or an event by its name, linked to its page.
#[derive(Clone)]
struct Correspondent {
    name: String,
    link: Option<String>,
}

/// What a correspondent whose account is gone is called.
const DELETED: &str = "A deleted account";

impl Correspondent {
    /// Each of `ids` that is an account, a project or an event.
    async fn all(ids: &[Ulid]) -> Result<HashMap<Ulid, Correspondent>, Error> {
        let mut found: HashMap<Ulid, Correspondent> = public_names(ids)
            .await?
            .into_iter()
            .map(|(id, PublicName { name, link })| (id, Correspondent { name, link }))
            .collect();
        let others: Vec<String> = ids
            .iter()
            .filter(|id| !found.contains_key(id))
            .map(Ulid::to_string)
            .collect();
        for entity in entity_summary::lookup_batch(&others).await? {
            found.insert(
                entity.id,
                Correspondent {
                    link: Some(entity_summary::entity_link(&entity)),
                    name: entity.name,
                },
            );
        }
        Ok(found)
    }

    async fn of(id: Ulid) -> Result<Correspondent, Error> {
        Ok(Correspondent::all(&[id])
            .await?
            .remove(&id)
            .unwrap_or_else(Correspondent::deleted))
    }

    fn deleted() -> Correspondent {
        Correspondent {
            name: DELETED.to_owned(),
            link: None,
        }
    }
}

/// How a message stands with review, for the box that sent it, when it
/// hasn't simply been delivered, as orrery notes it.
fn review_note(delivery: Delivery) -> Option<&'static str> {
    match delivery {
        Delivery::Delivered => None,
        Delivery::Pending => Some("Awaiting review"),
        Delivery::Refused => Some("Not delivered"),
    }
}

/// A conversation in full, and the reply to it.
#[derive(TemplateOnce)]
#[template(path = "pages/message_box_conversation.stpl.html")]
struct ConversationPage {
    back: (String, &'static str),
    subject: String,
    correspondent: Correspondent,
    messages: Vec<Shown>,
    noun: &'static str,
    reply: Compose,
}

/// One of a conversation's messages, as shown.
struct Shown {
    from_box: bool,
    from: String,
    when: String,

    /// How it stands with review, if the box sent it and it hasn't simply
    /// been delivered.
    note: Option<&'static str>,
    body: String,
}

/// The conversation `topic_id` of `owner`'s box, its correspondent, and its
/// messages as the box sees them, oldest first: those the box sent that
/// wait for review or that review refused among them; `None` if it isn't
/// one of the box's.
async fn conversation_of(
    owner: &Owner,
    topic_id: Ulid,
) -> Result<Option<(TopicInfo, Ulid, Vec<PostInfo>)>, Error> {
    let Ok(topic) = request::<TopicInfo>("forum.topics.get", topic_id.to_string()).await else {
        return Ok(None);
    };
    // A conversation is between the owner of the inbox it's in and whoever
    // began it, either of whom may be the box.
    let correspondent = if topic.forum_id == owner.id {
        topic.author_id
    } else if topic.author_id == owner.id {
        topic.forum_id
    } else {
        return Ok(None);
    };

    let mut posts = Vec::new();
    loop {
        let page: Vec<PostInfo> = request(
            "forum.posts.list",
            PostListQuery {
                topic_id,
                limit: Some(POSTS_AT_ONCE),
                offset: Some(posts.len() as i64),
                viewer_id: Some(owner.id),
                with_refused: true,
            },
        )
        .await?;
        if page.is_empty() {
            break;
        }
        posts.extend(page);
    }
    if posts.is_empty() {
        return Ok(None);
    }
    Ok(Some((topic, correspondent, posts)))
}

/// A moment as the box shows its day: "December 7, 2026".
fn date(when: &str) -> String {
    match when.parse::<Timestamp>() {
        Ok(at) => at.strftime("%B %-d, %Y").to_string(),
        Err(_) => when.to_string(),
    }
}

fn reply_form(owner: &Owner, topic_id: Ulid) -> Compose {
    Compose::new("box-reply", owner.conversation_path(topic_id)).reply()
}

async fn read(
    kind: EntityKind,
    slug: String,
    topic_id: Ulid,
    user_info: Option<Arc<BasicInfo>>,
    reply: Option<(Written, Result<String, String>)>,
) -> Result<Response, Error> {
    let here = conversation_path(kind, &slug, topic_id);
    let (owner, user) = match Owner::of(kind, slug, &here, user_info).await? {
        Ok(found) => found,
        Err(response) => return Ok(response),
    };
    let Some((topic, correspondent_id, posts)) = conversation_of(&owner, topic_id).await? else {
        return Ok(StatusCode::NOT_FOUND.into_response());
    };

    // Reading it reads it for the box, whose editors share it; an agent
    // (crate::agent) only looks, leaving it unread for them.
    if !user.is_agent() {
        send(
            "forum.messaging.read",
            MarkMessageRead {
                user_id: owner.id,
                topic_id,
            },
        )
        .await?;
    }

    let correspondent = Correspondent::of(correspondent_id).await?;
    let heard_from = posts.iter().any(|post| post.author_id != owner.id);
    let back = if heard_from {
        Folder::Inbox
    } else {
        Folder::Sent
    };
    let messages = posts
        .into_iter()
        .map(|post| {
            let from_box = post.author_id == owner.id;
            Shown {
                from_box,
                from: if from_box {
                    owner.name.clone()
                } else {
                    correspondent.name.clone()
                },
                when: post.created_at.to_string(),
                note: if from_box {
                    review_note(post.delivery())
                } else {
                    None
                },
                body: crate::rich_text::text_html(post.content.trim()),
            }
        })
        .collect();

    let form = reply_form(&owner, topic_id);
    let reply = match reply {
        Some((written, outcome)) => form.sent(written, outcome),
        None => form,
    };
    let page = ConversationPage {
        back: (owner.path(back), back.label()),
        subject: topic.title,
        correspondent,
        messages,
        noun: owner.noun(),
        reply,
    };
    owner.respond(page, here, user).await
}

/// Answers the conversation `topic_id` as its box's owner, delivered at
/// once: the project (or event) is writing back, not a member writing to
/// it, so neither review nor the daily limit applies. It isn't sent to a
/// member who doesn't accept messages. A message sent shows
/// the conversation again, with it; with htmx, just the form, saying so.
async fn answer(
    kind: EntityKind,
    slug: String,
    topic_id: Ulid,
    user_info: Option<Arc<BasicInfo>>,
    htmx: bool,
    written: Written,
) -> Result<Response, Error> {
    let here = conversation_path(kind, &slug, topic_id);
    let (owner, _) = match Owner::of(kind, slug.clone(), &here, user_info.clone()).await? {
        Ok(found) => found,
        Err(response) => return Ok(response),
    };
    if conversation_of(&owner, topic_id).await?.is_none() {
        return Ok(StatusCode::NOT_FOUND.into_response());
    }

    let form = reply_form(&owner, topic_id);
    let outcome = match form.problem(&written) {
        Some(problem) => Err(problem.to_owned()),
        None => {
            let outcome: SendOutcome = request(
                "forum.messaging.reply",
                ReplyToMessage {
                    user_id: owner.id,
                    topic_id,
                    body: written.body.clone(),
                    pre_approved: true,
                },
            )
            .await?;
            Sent::from(outcome).said()
        }
    };

    if htmx {
        return Ok(Html(form.sent(written, outcome).render_once()?).into_response());
    }
    read(kind, slug, topic_id, user_info, Some((written, outcome))).await
}

#[handler]
pub async fn project_inbox(
    Path(slug): Path<String>,
    Query(listing): Query<Listing>,
    Authenticated(user_info): Authenticated,
) -> Result<Response, Error> {
    list(EntityKind::Project, slug, Folder::Inbox, listing, user_info).await
}

#[handler]
pub async fn project_sent(
    Path(slug): Path<String>,
    Query(listing): Query<Listing>,
    Authenticated(user_info): Authenticated,
) -> Result<Response, Error> {
    list(EntityKind::Project, slug, Folder::Sent, listing, user_info).await
}

#[handler]
pub async fn project_conversation(
    Path((slug, topic_id)): Path<(String, Ulid)>,
    Authenticated(user_info): Authenticated,
) -> Result<Response, Error> {
    read(EntityKind::Project, slug, topic_id, user_info, None).await
}

#[handler]
pub async fn project_reply(
    Path((slug, topic_id)): Path<(String, Ulid)>,
    Authenticated(user_info): Authenticated,
    req: &poem::Request,
    Form(written): Form<Written>,
) -> Result<Response, Error> {
    let htmx = crate::htmx::from_htmx(req);
    answer(
        EntityKind::Project,
        slug,
        topic_id,
        user_info,
        htmx,
        written,
    )
    .await
}

#[handler]
pub async fn event_inbox(
    Path(slug): Path<String>,
    Query(listing): Query<Listing>,
    Authenticated(user_info): Authenticated,
) -> Result<Response, Error> {
    list(EntityKind::Event, slug, Folder::Inbox, listing, user_info).await
}

#[handler]
pub async fn event_sent(
    Path(slug): Path<String>,
    Query(listing): Query<Listing>,
    Authenticated(user_info): Authenticated,
) -> Result<Response, Error> {
    list(EntityKind::Event, slug, Folder::Sent, listing, user_info).await
}

#[handler]
pub async fn event_conversation(
    Path((slug, topic_id)): Path<(String, Ulid)>,
    Authenticated(user_info): Authenticated,
) -> Result<Response, Error> {
    read(EntityKind::Event, slug, topic_id, user_info, None).await
}

#[handler]
pub async fn event_reply(
    Path((slug, topic_id)): Path<(String, Ulid)>,
    Authenticated(user_info): Authenticated,
    req: &poem::Request,
    Form(written): Form<Written>,
) -> Result<Response, Error> {
    let htmx = crate::htmx::from_htmx(req);
    answer(EntityKind::Event, slug, topic_id, user_info, htmx, written).await
}

#[cfg(test)]
mod tests {
    use assert2::check;

    use super::*;

    #[test]
    fn each_folder_is_under_its_owners_page() {
        check!(
            path(EntityKind::Project, "fern-watch", Folder::Inbox)
                == "/projects/fern-watch/messages"
        );
        check!(
            path(EntityKind::Project, "fern-watch", Folder::Sent)
                == "/projects/fern-watch/messages/sent"
        );
        check!(path(EntityKind::Event, "bioblitz", Folder::Inbox) == "/events/bioblitz/messages");
    }

    #[test]
    fn a_listing_keeps_whether_its_older_through_its_pages() {
        let base = "/projects/x/messages";
        check!(Listing::default().url(base, 0) == base);
        check!(Listing::older().url(base, 0) == "/projects/x/messages?older=true");
        check!(Listing::older().url(base, 2) == "/projects/x/messages?older=true&page=3");
        check!(Listing::default().url(base, 1) == "/projects/x/messages?page=2");
    }

    #[test]
    fn what_the_box_sent_is_noted_as_orrery_notes_it() {
        check!(review_note(Delivery::Delivered) == None);
        check!(review_note(Delivery::Pending) == Some("Awaiting review"));
        check!(review_note(Delivery::Refused) == Some("Not delivered"));
    }

    #[test]
    fn days_are_shown_as_orrery_shows_them() {
        check!(date("2026-12-07T15:15:03.171419Z") == "December 7, 2026");
    }
}
