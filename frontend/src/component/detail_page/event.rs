//! An event's page.

use std::{collections::HashMap, sync::Arc};

use anyhow::Error;
use common::{
    message::user::BasicInfo, shared::db, timestring::TimeString,
};
use sailfish::TemplateOnce;
use ulid::Ulid;

use super::{
    ContactDisplay, DetailPageKind, DetailPageStatus, EditableFields, ManagerDisplay, OpenGraph,
    PublishStatus, contacts, edit_permission, likes, managers, page_response, shown_tags,
};
use crate::{
    component::{Component, Head, detail_page_edit::choice_field_value},
    event::EventStatus,
    peering::LoadStorePeered,
};

/// The page of the event `target_id`, before it's loaded.
pub struct EventPage {
    pub target_id: Ulid,
    /// Whether the page is published, which staff are shown.
    pub published: bool,
    /// Whether the page was opened straight after the event was submitted
    /// for review ([`crate::event::NEW_SUBMISSION_QUERY`]), which thanks the
    /// submitter.
    pub new_submission: bool,
}

impl EventPage {
    /// The whole page, served at `path`.
    pub async fn response(
        self,
        user_info: Option<Arc<BasicInfo>>,
        path: String,
    ) -> Result<poem::Response, Error> {
        let content = self.prepare(user_info.clone()).await?;

        let mut head = Head::default().with_maplibre();
        if content.can_edit {
            head = head.with_quill().with_event_editors();
        }
        let open_graph = OpenGraph {
            title: content.name.clone(),
            description: content.meta_description.clone(),
            image: content.image.clone(),
        };

        page_response(content, head, open_graph, path, user_info).await
    }
}

#[derive(TemplateOnce)]
#[template(path = "pages/event_page_content.stpl.html")]
pub struct EventPageContent {
    pub target_id: String,
    pub publish_status: PublishStatus,
    /// Whether the page thanks the person who just submitted it for review.
    pub new_submission: bool,

    // Hero
    pub name: String,
    pub presenter: String,
    pub image: String,
    pub image_credit: String,
    pub url: String,
    pub status: DetailPageStatus,

    // Engagement
    pub like_count: i64,
    pub user_has_liked: bool,

    pub description: String,
    /// Plain-text excerpt of the description, for the og:description share tag.
    pub meta_description: String,
    pub how_to_join: String,

    // Location
    pub location_type: String,
    pub entirely_online: bool,
    /// Held at its address, and can also be joined online.
    pub also_online: bool,
    pub has_point: bool,
    /// The event's region as a GeoJSON string, for the inline map.
    pub region_geojson: Option<String>,

    pub tags: Vec<String>,

    pub instances: Box<[crate::event::EventInstance]>,
    /// The event's venue's time zone, which its dates are shown on; `None`
    /// shows them on the viewer's clocks.
    pub event_zone: Option<jiff::tz::TimeZone>,
    /// How people sign up for the event.
    pub registration: crate::event::registration::EventRegistration,
    /// What attending the event costs.
    pub admission: crate::event::admission::EventAdmission,
    /// The group the event is limited to, in the organizer's words; empty
    /// when it's open to everyone.
    pub limited_to: String,
    /// The values of the ages the event suits, in list order.
    pub ages: Vec<crate::choice::ChoiceValue>,
    /// The larger event the event is part of, as it is saved.
    pub part_of: Option<Ulid>,
    /// It, while it is published.
    pub larger_event: Option<crate::event::part_of::LargerEvent>,

    pub contacts: Vec<ContactDisplay>,
    /// Non-staff page managers (editors), shown to editors only.
    pub managers: Vec<ManagerDisplay>,

    pub user_info: Option<Arc<BasicInfo>>,

    // Editing permissions
    pub can_edit: bool,
    pub is_staff_editor: bool,

    /// Additional editable fields, for editors only.
    pub additional_fields: Vec<crate::component::detail_page_edit::AdditionalField>,

    /// What the organizer said about promoting the event on Facebook, shown
    /// to editors only.
    pub facebook_event: crate::event::facebook::FacebookEvent,

    pub fields: EditableFields,
}

impl Component for EventPage {
    type Param = Option<Arc<BasicInfo>>;
    type Prepared = EventPageContent;

    async fn prepare(self, user_info: Self::Param) -> Result<Self::Prepared, Error> {
        let id_str = self.target_id.to_string();

        let row = sqlx::query!(
            r#"
            SELECT
                name,
                published_at IS NOT NULL as "ever_published!: bool",
                status as "status: EventStatus",
                presenter,
                description,
                image,
                image_credit,
                url,
                how_to_join,
                location_type,
                entirely_online as "entirely_online: bool",
                also_online as "also_online: bool",
                location_name,
                location_description,
                address,
                city,
                state,
                zip,
                country,
                ticketing_begins,
                ticket_url,
                registration,
                admission,
                cost,
                limited_to,
                part_of,
                AsGeoJSON(regions) as "region_geojson: Option<String>",
                point IS NOT NULL as "has_point: bool",
                ST_Y(point) as "latitude: f64",
                ST_X(point) as "longitude: f64",
                facebook_event as "facebook_event: bool",
                facebook_event_url,
                facebook_event_requested as "facebook_event_requested: bool"
            FROM events
            WHERE event_id = ?
            "#,
            id_str
        )
        .fetch_optional(db())
        .await?
        .ok_or_else(|| anyhow::anyhow!("Event not found: {}", self.target_id))?;

        let event_id = self.target_id;

        let (tags, instances, (like_count, user_has_liked), (can_edit, is_staff_editor)) = tokio::try_join!(
            async {
                sqlx::query_scalar!(
                    "SELECT tag FROM event_tags WHERE event_id = ? ORDER BY tag",
                    id_str
                )
                .fetch_all(db())
                .await
                .map_err(Error::from)
            },
            crate::event::read_instances(db(), &id_str),
            likes(event_id, user_info.as_deref()),
            edit_permission(user_info.as_deref(), DetailPageKind::Event.page(event_id)),
        )?;

        let tags = shown_tags(tags, is_staff_editor);

        // The larger event this one is part of, linked while published.
        let part_of = row.part_of.as_deref().map(str::parse::<Ulid>).transpose()?;
        let larger_event = match part_of {
            Some(part_of) => crate::event::part_of::LargerEvent::published(part_of).await?,
            None => None,
        };
        let ages =
            crate::choice::ChoiceValue::picked_by(crate::choice::ChoiceList::Audience, &id_str)
                .await?;

        let contacts = contacts(DetailPageKind::Event, &id_str).await?;
        let managers = if can_edit {
            managers(DetailPageKind::Event, &id_str).await?
        } else {
            Vec::new()
        };

        let additional_fields = if can_edit {
            crate::component::detail_page_edit::load_additional_fields(
                &id_str,
                DetailPageKind::Event,
            )
            .await
            .unwrap_or_default()
        } else {
            Vec::new()
        };

        // Render editable fields from the row we already loaded — no extra queries.
        let mut field_values: HashMap<&'static str, String> = HashMap::from([
            ("presenter", row.presenter.clone()),
            ("name", row.name.clone()),
            ("url", row.url.clone()),
            ("description", row.description.clone()),
            (
                "entirely_online",
                (if row.entirely_online { "true" } else { "false" }).to_string(),
            ),
            ("location_name", row.location_name),
            ("location_description", row.location_description),
            ("address", row.address),
            ("city", row.city),
            ("state", row.state),
            ("zip", row.zip),
            ("country", row.country),
            ("how_to_join", row.how_to_join.clone()),
            ("tags", tags.join(", ")),
        ]);
        for &field in crate::component::detail_page_edit::editable_field_list(DetailPageKind::Event)
        {
            if let Some(list) =
                crate::component::detail_page_edit::choice_field(field, DetailPageKind::Event)
            {
                field_values.insert(field, choice_field_value(list, &id_str).await?);
            }
        }
        let fields =
            EditableFields::render(&id_str, DetailPageKind::Event, can_edit, &field_values).await;

        let status: DetailPageStatus = row.status.into();

        let (description_html, description_delta) =
            crate::rich_text::rendered(&row.description);
        let (how_to_join_html, how_to_join_delta) =
            crate::rich_text::rendered(&row.how_to_join);

        let meta_description = common::quill::delta_to_excerpt(
            description_delta.as_deref().unwrap_or(&row.description),
            200,
        );

        // Save back normalized Delta so future renders skip conversion
        if description_delta.is_some() || how_to_join_delta.is_some() {
            tokio::spawn(async move {
                if let Some(delta) = description_delta {
                    let field = crate::event::field::EventField {
                        event_id,
                        field: crate::event::field::EventFieldValue::Description(delta),
                    };
                    if let Err(e) = field.store().await {
                        tracing::warn!("Failed to save normalized event description delta: {e}");
                    }
                }
                if let Some(delta) = how_to_join_delta {
                    let field = crate::event::field::EventField {
                        event_id,
                        field: crate::event::field::EventFieldValue::HowToJoin(delta),
                    };
                    if let Err(e) = field.store().await {
                        tracing::warn!("Failed to save normalized event how_to_join delta: {e}");
                    }
                }
            });
        }

        let event_zone = crate::event::zone::EventVenue {
            latitude: row.latitude,
            longitude: row.longitude,
            location_type: &row.location_type,
            entirely_online: row.entirely_online,
        }
        .zone();

        Ok(EventPageContent {
            fields,
            publish_status: PublishStatus::of(self.published, row.ever_published),
            new_submission: self.new_submission,
            target_id: id_str,
            name: row.name,
            presenter: row.presenter,
            image: row.image,
            image_credit: row.image_credit,
            url: row.url,
            status,
            like_count,
            user_has_liked,
            description: description_html,
            meta_description,
            how_to_join: how_to_join_html,
            location_type: row.location_type,
            entirely_online: row.entirely_online,
            also_online: row.also_online,
            has_point: row.has_point,
            region_geojson: row.region_geojson.flatten(),
            tags,
            instances,
            event_zone,
            registration: crate::event::registration::EventRegistration {
                registration: crate::event::registration::Registration::parse(&row.registration),
                ticket_url: row.ticket_url,
                ticketing_begins: row
                    .ticketing_begins
                    .and_then(|s| TimeString::try_from(s).ok()),
            },
            admission: crate::event::admission::EventAdmission {
                admission: crate::event::admission::Admission::parse(&row.admission),
                cost: row.cost,
            },
            limited_to: row.limited_to,
            ages,
            part_of,
            larger_event,
            contacts,
            managers,
            user_info,
            can_edit,
            is_staff_editor,
            additional_fields,
            facebook_event: crate::event::facebook::FacebookEvent::from_columns(
                row.facebook_event,
                row.facebook_event_url,
                row.facebook_event_requested,
            ),
        })
    }
}
