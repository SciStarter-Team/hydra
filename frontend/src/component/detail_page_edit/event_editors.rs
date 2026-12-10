//! What an event's edit page changes besides its form, which orrery's event
//! form doesn't ask: its contacts, its managers, its Facebook answers and
//! its status, each changed on its own as
//! it's changed, through its own requests. The admin's event page shows the
//! same, under the same form, so staff change everything an organizer does
//! without a copy of either.

use anyhow::Error;
use common::shared::db;
use sailfish::TemplateOnce;
use ulid::Ulid;

use super::{
    AdditionalFieldsDisplay, ContactsDisplay, DetailPageKind, FacebookEventDisplay,
    ManagersDisplay, load_manager_ids,
};
use crate::event::facebook::FacebookEvent;

/// The edit page's panels for one event.
#[derive(TemplateOnce)]
#[template(path = "site/event_edit_panels.stpl.html")]
pub struct EventEditPanels {
    contacts: ContactsDisplay,
    managers: ManagersDisplay,
    facebook: FacebookEventDisplay,
    additional: AdditionalFieldsDisplay,
}

impl EventEditPanels {
    /// The panels of the event `event_id`, as it now stands, for someone
    /// who may edit it.
    pub async fn load(event_id: Ulid) -> Result<Self, Error> {
        let id = event_id.to_string();
        let facebook = sqlx::query!(
            r#"SELECT facebook_event AS "facebook_event: bool",
                      facebook_event_url,
                      facebook_event_requested AS "facebook_event_requested: bool"
               FROM events WHERE event_id = ?"#,
            id
        )
        .fetch_one(db())
        .await?;
        let managers = load_manager_ids(event_id).await?;

        Ok(EventEditPanels {
            contacts: ContactsDisplay {
                target_id: id.clone(),
                contacts: crate::component::detail_page::contacts(DetailPageKind::Event, &id)
                    .await?,
                can_edit: true,
            },
            managers: ManagersDisplay::of(id.clone(), &managers, None).await,
            facebook: FacebookEventDisplay {
                target_id: id.clone(),
                facebook_event: FacebookEvent::from_columns(
                    facebook.facebook_event,
                    facebook.facebook_event_url,
                    facebook.facebook_event_requested,
                ),
                refused: None,
            },
            additional: AdditionalFieldsDisplay::load(&id).await?,
        })
    }
}
