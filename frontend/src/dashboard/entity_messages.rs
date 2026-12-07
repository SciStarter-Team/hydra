//! Where a project's or an event's messages used to be read, on the
//! dashboard: each address now leads to the page that took its place, so
//! that links and bookmarks to them still arrive. A project's or event's
//! box is read in its Messages tab (`crate::message_box`), and a project
//! writes to its participants from its Volunteer Manager
//! (`crate::project::participants`).

use anyhow::Error;
use common::message::dashboard::EntitySummaryKind;
use poem::{
    IntoResponse, Response, handler,
    http::StatusCode,
    web::{Path, Redirect},
};
use ulid::Ulid;

use crate::{
    dashboard::entity_summary,
    entity::EntityKind,
    message_box::{self, Folder},
    project::editor_nav::EditorPage,
};

/// The kind and slug of the project or event `entity_id`, if it is one.
async fn entity(entity_id: &str) -> Result<Option<(EntityKind, String)>, Error> {
    Ok(entity_summary::lookup_batch(&[entity_id.to_string()])
        .await?
        .into_iter()
        .next()
        .map(|summary| {
            let kind = match summary.kind {
                EntitySummaryKind::Project => EntityKind::Project,
                EntitySummaryKind::Event => EntityKind::Event,
            };
            (kind, summary.slug)
        }))
}

fn moved(to: Option<String>) -> Response {
    match to {
        Some(to) => Redirect::moved_permanent(to).into_response(),
        None => StatusCode::NOT_FOUND.into_response(),
    }
}

/// `/dashboard/owned/<id>/messages`: its Inbox.
#[handler]
pub async fn inbox(Path(entity_id): Path<String>) -> Result<Response, Error> {
    let to = entity(&entity_id).await?;
    Ok(moved(to.map(|(kind, slug)| {
        message_box::path(kind, &slug, Folder::Inbox)
    })))
}

/// `/dashboard/owned/<id>/messages/<topic>`: the conversation.
#[handler]
pub async fn thread(Path((entity_id, topic_id)): Path<(String, Ulid)>) -> Result<Response, Error> {
    let to = entity(&entity_id).await?;
    Ok(moved(to.map(|(kind, slug)| {
        message_box::conversation_path(kind, &slug, topic_id)
    })))
}

/// `/dashboard/owned/<id>/broadcast`: a project's Volunteer Manager, from
/// which it writes to its participants. An event never had one.
#[handler]
pub async fn broadcast(Path(entity_id): Path<String>) -> Result<Response, Error> {
    let to = entity(&entity_id).await?;
    Ok(moved(to.and_then(|(kind, slug)| {
        (kind == EntityKind::Project).then(|| EditorPage::Participants.path(&slug))
    })))
}
