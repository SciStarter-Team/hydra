//! The switch on a published event's page that takes it out of the listings,
//! in the old edit page's words, as orrery's event form offers it (Darlene,
//! 2026-11-24): an organizer cancelling or postponing the event turns it to
//! "NOT Published". Publishing is staff's, after review, so the switch is
//! offered only while the event is published, and once it is turned off the
//! organizer is told that staff can publish the event again. Each change on
//! the page is saved as it is made, so turning the switch off asks first.

use anyhow::Error;
use common::{
    message::{log::Housekeeping, user::BasicInfo},
    service::log_activity,
    shared::db,
};
use poem::{IntoResponse, Response, web::Html};
use sailfish::TemplateOnce;
use ulid::Ulid;

use crate::{
    component::detail_page::PublishStatus,
    entity::{Entity, EntityKind},
};

use super::{instance_editor, internal_error};

/// The switch, in the state the event's publication is in.
#[derive(TemplateOnce)]
#[template(path = "site/event_publish_switch.stpl.html")]
pub struct EventPublishSwitch {
    pub target_id: String,
    pub status: PublishStatus,

    /// Whether the switch has just been turned off, and the organizer is
    /// asked whether to take the event out of the listings.
    pub confirming: bool,

    /// Who just changed the switch, when this answers a change: the label
    /// over the event's name, and the staff bar's to staff, change with it,
    /// out of band.
    pub changed: Option<Viewer>,
}

/// Who changed an event's publication, which decides what else on its page
/// shows it.
#[derive(Debug, Clone, Copy)]
pub struct Viewer {
    pub is_staff: bool,
}

/// The label over an unpublished event's name, saying it isn't listed, to
/// those who can see it (Darlene's review); nothing, but its place, over a
/// published one's.
#[derive(TemplateOnce)]
#[template(path = "site/event_publish_label.stpl.html")]
pub struct EventPublishLabel {
    pub status: PublishStatus,
    /// Whether it replaces the label on the page, out of band.
    pub oob: bool,
}

impl EventPublishSwitch {
    /// The switch for the event `id` as its publication now stands.
    pub async fn load(id: &str) -> Result<Self, Error> {
        Ok(EventPublishSwitch {
            target_id: id.to_string(),
            status: status_of(id).await?,
            confirming: false,
            changed: None,
        })
    }
}

/// Whether the event `id` is published, and whether it ever was, as its page
/// tells it.
async fn status_of(id: &str) -> Result<PublishStatus, Error> {
    let row = sqlx::query!(
        r#"SELECT COALESCE(e.publish, 0) AS "published!: bool",
                  ev.published_at IS NOT NULL AS "ever_published!: bool"
           FROM events ev
           LEFT JOIN entities e ON e.target = ev.event_id AND e.kind = 'Event'
           WHERE ev.event_id = ?"#,
        id
    )
    .fetch_one(db())
    .await?;
    Ok(PublishStatus::of(row.published, row.ever_published))
}

fn respond(switch: EventPublishSwitch) -> poem::Result<Response> {
    Ok(Html(switch.render_once().map_err(internal_error)?).into_response())
}

/// GET `/-detail/:id/publish`: the switch as the event's publication stands.
pub async fn show(id: &str, user: Option<&BasicInfo>) -> poem::Result<Response> {
    instance_editor(id, user).await?;
    respond(EventPublishSwitch::load(id).await.map_err(internal_error)?)
}

/// GET `/-detail/:id/publish/confirm`: the switch turned off, asking whether
/// to take the event out of the listings. Only a published event asks.
pub async fn confirm(id: &str, user: Option<&BasicInfo>) -> poem::Result<Response> {
    instance_editor(id, user).await?;
    let mut switch = EventPublishSwitch::load(id).await.map_err(internal_error)?;
    switch.confirming = switch.status.is_published();
    respond(switch)
}

/// DELETE `/-detail/:id/publish`: take the event out of the listings.
pub async fn unpublish(id: &str, user: Option<&BasicInfo>) -> poem::Result<Response> {
    let is_staff = instance_editor(id, user).await?;
    let user = user.expect("an editor is signed in");
    let target = Ulid::from_string(id).map_err(|e| {
        poem::Error::from_string(e.to_string(), poem::http::StatusCode::BAD_REQUEST)
    })?;

    if status_of(id).await.map_err(internal_error)?.is_published() {
        Entity::unpublish_page(EntityKind::Event, target)
            .await
            .map_err(internal_error)?;
        let _ = log_activity(
            None,
            Housekeeping::EntityUnpublish,
            user.user_id,
            target,
            None::<String>,
        )
        .await;
    }

    let mut switch = EventPublishSwitch::load(id).await.map_err(internal_error)?;
    switch.changed = Some(Viewer { is_staff });
    respond(switch)
}

#[cfg(test)]
mod tests {
    use assert2::check;

    use super::*;

    fn switch(status: PublishStatus, confirming: bool) -> String {
        EventPublishSwitch {
            target_id: "01JN83CEPG945JDYRZAJT1BQRW".to_string(),
            status,
            confirming,
            changed: None,
        }
        .render_once()
        .unwrap()
    }

    #[test]
    fn a_published_event_offers_the_switch_on() {
        let html = switch(PublishStatus::Published, false);
        check!(html.contains(r#"role="switch""#));
        check!(html.contains("checked"));
        check!(html.contains("NOT Published"));
        check!(html.contains(
            "Toggling to &ldquo;NOT PUBLISHED&rdquo; takes your event out of public search results. Please do this if you are cancelling or postponing your event."
        ));
        check!(html.contains(r#"hx-get="/-detail/01JN83CEPG945JDYRZAJT1BQRW/publish/confirm""#));
    }

    #[test]
    fn turning_it_off_asks_first() {
        let html = switch(PublishStatus::Published, true);
        check!(!html.contains("checked"));
        check!(html.contains("Take this event out of public search results?"));
        check!(html.contains(r#"hx-delete="/-detail/01JN83CEPG945JDYRZAJT1BQRW/publish""#));
        check!(html.contains("Keep it published"));
    }

    #[test]
    fn once_taken_out_only_staff_publish_it_again() {
        let html = switch(PublishStatus::Unpublished, false);
        check!(!html.contains(r#"role="switch""#));
        check!(html.contains("SciStarter staff"));
    }

    #[test]
    fn an_event_never_published_is_offered_nothing() {
        let html = switch(PublishStatus::NotYetPublished, false);
        check!(!html.contains(r#"role="switch""#));
        check!(!html.contains("SciStarter staff"));
    }

    #[test]
    fn taking_it_out_relabels_the_page() {
        let html = EventPublishSwitch {
            target_id: "01JN83CEPG945JDYRZAJT1BQRW".to_string(),
            status: PublishStatus::Unpublished,
            confirming: false,
            changed: Some(Viewer { is_staff: true }),
        }
        .render_once()
        .unwrap();
        check!(html.contains(r#"id="event-publish-label""#));
        check!(html.contains(r#"id="staff-publish-status""#));
        check!(html.contains("Not published"));
    }
}
