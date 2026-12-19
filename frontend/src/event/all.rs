use std::collections::BTreeSet;

use indexmap::IndexSet;

use common::{
    insensitivestring::InsensitiveString, shared::db, timestring::TimeString,
    transaction::Immediate,
};
use ulid::Ulid;

use crate::{
    audience::SavedAudience,
    choice::{ChoiceList, ChoiceValue},
    contact::Contact,
    peering::LoadStorePeered,
};

use super::{
    EventInstance, admission::Admission, facebook::FacebookEvent, registration::Registration,
};

/// Container for all event fields.
///
/// ⚠️  **PERFORMANCE WARNING**: This structure loads ALL 20+ event fields from the database.
/// Only use when you actually need most/all fields. For common operations, use direct SQL queries:
///
/// ```rust
/// // ❌ DON'T: Loading full object just for name and presenter
/// let event = EventAll::load(ulid).await?;
/// println!("{}: {}", event.name, event.presenter);
///
/// // ✅ DO: Direct query for specific fields
/// let result = sqlx::query!(
///     r#"SELECT "name", "presenter" FROM "events" WHERE "event_id" = ?"#,
///     ulid_str
/// ).fetch_one(db()).await?;
/// ```
///
/// This structure's primary purpose is for receiving data synchronizations. It should
/// not be used casually for other purposes, since there are more efficient options in most cases.
///
/// Note: The `tags_text` database column is NOT included here as it's
/// a computed field for FTS search optimization, not a real event field.
/// Tags are managed separately via the event_tags table, which keeps them in
/// the order they were given.
#[derive(Default, Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct EventAll {
    pub event_id: Ulid,
    pub created: TimeString,
    pub flagged: bool,
    pub admin_notes: String,
    pub welcomed: bool,
    pub page_creator_id: Ulid,        // NB was "owner"
    pub page_editor_ids: Box<[Ulid]>, // NB was "managers"
    pub event_last_editor: Option<Ulid>,
    pub event_last_edited: Option<TimeString>,
    pub scistarter_last_editor: Option<Ulid>,
    pub scistarter_last_edited: Option<TimeString>,
    pub name: String,
    pub tags: IndexSet<InsensitiveString>,
    pub description: String,
    pub origin: String,

    /// The identifier a partner gave the event when it added it through the
    /// API, by which it updates it; blank for one that wasn't.
    pub guid: String,

    pub contacts: Box<[Contact]>,
    pub presenter: String,
    pub url: String,

    /// Its social media accounts, as the forms save them
    /// ([`crate::social_accounts`]).
    pub twitter_name: String,
    pub facebook_page: String,
    pub instagram_page: String,
    pub linkedin_page: String,

    pub image: String,
    pub image_credit: String,
    pub how_to_join: String,

    /// The larger event it's part of: a campaign, a series, a festival.
    pub part_of: Option<Ulid>,

    /// The projects people take part in it through, each once, in the order
    /// they were picked: a list, not a set, so that two orders of the same
    /// projects are two versions of the event.
    pub projects: Vec<Ulid>,

    /// Orrery's id for it; none for an event made in hydra.
    pub legacy_id: Option<i64>,

    pub location_type: String,
    pub entirely_online: bool,
    /// Whether an event held at its address can also be joined online, at
    /// its `url`. Never set alongside `entirely_online`.
    pub also_online: bool,
    pub location_name: String,
    pub location_description: String,
    pub address: String,
    pub city: String,
    pub zip: String,
    pub state: String,
    pub country: String,
    pub regions: Option<String>,
    pub point: Option<String>,

    /// The slugs of the event's formats, programs or campaigns, kinds of
    /// venue, topics, ages (`audience`) and audiences, from the lists
    /// [`crate::choice`] keeps. Who it's for is [`crate::audience`]'s.
    pub formats: BTreeSet<String>,
    pub programs: BTreeSet<String>,
    pub venues: BTreeSet<String>,
    pub topics: BTreeSet<String>,
    pub audience: BTreeSet<String>,
    pub audience_groups: BTreeSet<String>,

    /// Whether it's for specific audiences, rather than open to everyone.
    pub specific_audience: bool,

    /// When registration opens; never set for an event nobody registers
    /// for. See [`crate::event::registration`].
    pub ticketing_begins: Option<TimeString>,
    /// Where people register or get tickets, if that isn't the event's own
    /// link.
    pub ticket_url: String,
    /// Whether people must register, or `None` for an event never asked.
    pub registration: Option<Registration>,
    /// Whether admission is free, paid or a suggested donation, or `None`
    /// for an event never asked. See [`crate::event::admission`].
    pub admission: Option<Admission>,
    /// The price or the suggested donation, once `admission` is answered;
    /// before, what it costs to attend, in the organizer's words.
    pub cost: String,
    /// More about who the event is for, in the organizer's words ("Members
    /// only, others welcome"), which one open to everyone may have too.
    pub limited_to: String,
    pub outcomes_label: Option<String>,
    pub outcomes_link: Option<String>,
    pub circuit_id: Option<String>,
    pub instances: Box<[EventInstance]>,

    /// The ULID of the exchange the event was submitted through, if any.
    pub exchange: Option<String>,

    /// False while the event waits for the exchange it was submitted
    /// through to approve or reject it.
    pub reviewed: bool,

    /// When the event was first made public, or None while it never has
    /// been.
    pub published_at: Option<TimeString>,

    /// What the organizer said about promoting the event on Facebook.
    pub facebook_event: FacebookEvent,
}

/// Save a new event, made by `creator`: placed, stored, given its page
/// (public at once only when `published`), recorded, and announced to its
/// reviewers and its exchange's, as each way of adding one does. The event's
/// page is returned.
pub async fn persist_new_event(
    mut event: EventAll,
    creator: Ulid,
    exchange: Option<&crate::exchange::SubmissionExchange>,
    published: bool,
    submission: &crate::submission::Submission,
) -> Result<crate::entity::Entity, anyhow::Error> {
    use crate::entity::{Entity, EntityKind, EntityTarget};
    use crate::submission::{Arrival, SubmissionKind, announce};

    let name = event.name.clone();
    let event_id = event.event_id;

    // Placed before it's stored, so its peers are given the point.
    event.place().await;
    // Persist (and distribute to peers) via LoadStorePeered.
    event.store().await?;

    // Create the page entity. Unless it is published as it arrives, it
    // becomes publicly resolvable at /events/<slug> only once its reviewer
    // publishes it.
    let entity =
        Entity::new_by_name(&name, EntityKind::Event, EntityTarget::Ulid(event_id)).await?;
    let entity = Entity::new_with_publish(
        entity.slug(),
        *entity.kind(),
        entity.target().clone(),
        published,
    );
    entity.store().await?;

    common::service::log_activity(
        None,
        common::message::log::PageChange::EventCreate,
        creator,
        event_id,
        format!("name={name}"),
    )
    .await?;

    let arrival = Arrival {
        kind: SubmissionKind::Event,
        id: event_id,
        creator,
        exchange,
        published,
        submission,
    };

    // The event exists whether or not the mail about it could be queued.
    if let Err(err) = announce(arrival).await {
        tracing::error!(%event_id, ?err, "Could not tell everyone of a new event");
    }

    Ok(entity)
}

impl EventAll {
    /// Its social media accounts, as saved.
    pub fn accounts(&self) -> crate::social_accounts::Accounts<'_> {
        crate::social_accounts::Accounts {
            facebook: &self.facebook_page,
            instagram: &self.instagram_page,
            linkedin: &self.linkedin_page,
            x: &self.twitter_name,
        }
    }

    /// This event with what does not tell one version of it from another set
    /// aside, so that two versions are the same event exactly when their
    /// canonical forms are equal: the order of its editors, which orrery does
    /// not keep, and the ids of its contacts, which are minted afresh whenever
    /// the contacts are written wholesale.
    pub fn canonical(mut self) -> EventAll {
        self.page_editor_ids.sort_unstable();
        for contact in &mut self.contacts {
            contact.contact_id = Ulid::nil();
        }
        self
    }

    /// Place this event where [`crate::event::location::unpinned_point`]
    /// does, when it isn't pinned. Done by whatever makes the event, before
    /// it is stored, so that its peers are given the point rather than each
    /// looking for it, and an event copied from orrery keeps orrery's.
    pub async fn place(&mut self) {
        if self.point.is_none() {
            self.point = crate::event::location::unpinned_point(
                self.regions.as_deref(),
                [
                    &self.address,
                    &self.city,
                    &self.state,
                    &self.zip,
                    &self.country,
                ],
            )
            .await;
        }
    }

    /// Who the event is for, as it's saved.
    pub fn saved_audience(&self) -> SavedAudience {
        SavedAudience {
            specific: self.specific_audience,
            groups: self.audience_groups.clone(),
            ages: self.audience.clone(),
            details: self.limited_to.clone(),
        }
    }

    /// Save `audience` as who the event is for.
    pub fn set_audience(&mut self, audience: SavedAudience) {
        self.specific_audience = audience.specific;
        self.audience_groups = audience.groups;
        self.audience = audience.ages;
        self.limited_to = audience.details;
    }

    /// The lists an event picks from.
    pub const LISTS: [ChoiceList; 6] = [
        ChoiceList::EventFormat,
        ChoiceList::EventProgram,
        ChoiceList::EventVenue,
        ChoiceList::Topic,
        ChoiceList::Audience,
        ChoiceList::AudienceGroup,
    ];

    /// What the event picks from `list`, or `None` for a list events pick
    /// nothing from.
    pub fn picks(&self, list: ChoiceList) -> Option<&BTreeSet<String>> {
        match list {
            ChoiceList::EventFormat => Some(&self.formats),
            ChoiceList::EventProgram => Some(&self.programs),
            ChoiceList::EventVenue => Some(&self.venues),
            ChoiceList::Topic => Some(&self.topics),
            ChoiceList::Audience => Some(&self.audience),
            ChoiceList::AudienceGroup => Some(&self.audience_groups),
            ChoiceList::Activity => None,
        }
    }

    /// What the event picks from `list`, to change, or `None` for a list
    /// events pick nothing from.
    pub fn picks_mut(&mut self, list: ChoiceList) -> Option<&mut BTreeSet<String>> {
        match list {
            ChoiceList::EventFormat => Some(&mut self.formats),
            ChoiceList::EventProgram => Some(&mut self.programs),
            ChoiceList::EventVenue => Some(&mut self.venues),
            ChoiceList::Topic => Some(&mut self.topics),
            ChoiceList::Audience => Some(&mut self.audience),
            ChoiceList::AudienceGroup => Some(&mut self.audience_groups),
            ChoiceList::Activity => None,
        }
    }
}

impl LoadStorePeered for EventAll {
    type DatabaseKey = Ulid;

    const GROUP: &str = "event";
    const SPECIFIC: &str = "all";

    #[tracing::instrument]
    async fn save_to_database(&self) -> Result<(), anyhow::Error> {
        let event_id = self.event_id.to_string();
        let part_of = self.part_of.map(|u| u.to_string());
        let page_creator_id = self.page_creator_id.to_string();
        let facebook_event = self.facebook_event.has();
        let facebook_event_url = self.facebook_event.url();
        let facebook_event_requested = self.facebook_event.create_requested();
        // An event joined only online is not also joined online besides.
        let also_online = self.also_online && !self.entirely_online;
        let admission = Admission::stored(self.admission);
        let registration = Registration::stored(self.registration);

        let mut tx = Immediate::begin_with_retry(db(), None, None).await?;

        sqlx::query!(
            r#"insert or replace into "events" (
              "event_id",
              "created",
              "flagged",
              "admin_notes",
              "welcomed",
              "page_creator_id",
              "name",
              "description",
              "origin",
              "presenter",
              "url",
              "image",
              "image_credit",
              "how_to_join",
              "part_of",
              "location_type",
              "entirely_online",
              "location_name",
              "location_description",
              "address",
              "city",
              "zip",
              "state",
              "country",
              "ticketing_begins",
              "outcomes_label",
              "outcomes_link",
              "circuit_id",
              "regions",
              "point",
              "exchange",
              "reviewed",
              "facebook_event",
              "facebook_event_url",
              "facebook_event_requested",
              "also_online",
              "ticket_url",
              "cost",
              "limited_to",
              "published_at",
              "admission",
              "registration",
              "guid",
              "specific_audience",
              "twitter_name",
              "facebook_page",
              "instagram_page",
              "linkedin_page",
              "legacy_id"
            )
            values (
              ?1,
              ?2,
              ?3,
              ?4,
              ?5,
              ?6,
              ?7,
              ?8,
              ?9,
              ?10,
              ?11,
              ?12,
              ?13,
              ?14,
              ?15,
              ?16,
              ?17,
              ?18,
              ?19,
              ?20,
              ?21,
              ?22,
              ?23,
              ?24,
              ?25,
              ?26,
              ?27,
              ?28,
              case
                when ?29 is null then
                  null
                when substr(?29, 1, 1) == '{' and substr(?29, -1, 1) == '}' then
                  SetSRID(GeomFromGeoJSON(?29), 4326)
                else
                  GeomFromEWKT(?29)
              end,
              case
                when ?30 is null then
                  null
                when substr(?30, 1, 1) == '{' and substr(?30, -1, 1) == '}' then
                  SetSRID(GeomFromGeoJSON(?30), 4326)
                else
                  GeomFromEWKT(?30)
              end,
              ?31,
              ?32,
              ?33,
              ?34,
              ?35,
              ?36,
              ?37,
              ?38,
              ?39,
              ?40,
              ?41,
              ?42,
              ?43,
              ?44,
              ?45,
              ?46,
              ?47,
              ?48,
              ?49
            )"#,
            event_id,
            self.created,
            self.flagged,
            self.admin_notes,
            self.welcomed,
            page_creator_id,
            self.name,
            self.description,
            self.origin,
            self.presenter,
            self.url,
            self.image,
            self.image_credit,
            self.how_to_join,
            part_of,
            self.location_type,
            self.entirely_online,
            self.location_name,
            self.location_description,
            self.address,
            self.city,
            self.zip,
            self.state,
            self.country,
            self.ticketing_begins,
            self.outcomes_label,
            self.outcomes_link,
            self.circuit_id,
            self.regions,
            self.point,
            self.exchange,
            self.reviewed,
            facebook_event,
            facebook_event_url,
            facebook_event_requested,
            also_online,
            self.ticket_url,
            self.cost,
            self.limited_to,
            self.published_at,
            admission,
            registration,
            self.guid,
            self.specific_audience,
            self.twitter_name,
            self.facebook_page,
            self.instagram_page,
            self.linkedin_page,
            self.legacy_id,
        )
        .execute(&mut tx)
        .await?;

        // "page_editor_ids",
        sqlx::query!(
            r#"delete from event_page_editors where event_id = ?"#,
            event_id
        )
        .execute(&mut tx)
        .await?;

        for user_id in self.page_editor_ids.iter() {
            let user_id = user_id.to_string();
            sqlx::query!(
                r#"insert into event_page_editors (
                  "event_id",
                  "user_id"
                )
                values (
                  ?,
                  ?
                )"#,
                event_id,
                user_id,
            )
            .execute(&mut tx)
            .await?;
        }

        // "event_last_editor",
        // "event_last_edited",
        // "scistarter_last_editor",
        // "scistarter_last_edited",
        // Not stored: when a event changed is the activity log's to say. The
        // change is logged once, by whatever made it, rather than here, where
        // every peer saving its copy would log it again.

        for list in Self::LISTS {
            if let Some(slugs) = self.picks(list) {
                crate::choice::assign(&mut tx, &event_id, list, slugs).await?;
            }
        }

        crate::event::write_tags(&mut tx, &event_id, &self.tags).await?;
        crate::event::write_projects(&mut tx, &event_id, &self.projects).await?;

        //pub contacts: Box<[Contact]>,
        sqlx::query!(r#"delete from event_contacts where event_id = ?"#, event_id)
            .execute(&mut tx)
            .await?;

        for contact in self.contacts.iter() {
            let contact_id = contact.contact_id.to_string();
            sqlx::query!(
                r#"insert into event_contacts (
                  "contact_id",
                  "event_id",
                  "role",
                  "name",
                  "affiliation",
                  "email",
                  "phone",
                  "address",
                  "url"
                )
                values (
                  ?,
                  ?,
                  ?,
                  ?,
                  ?,
                  ?,
                  ?,
                  ?,
                  ?
                )"#,
                contact_id,
                event_id,
                contact.role,
                contact.name,
                contact.affiliation,
                contact.email,
                contact.phone,
                contact.address,
                contact.url,
            )
            .execute(&mut tx)
            .await?;
        }

        crate::event::write_instances(&mut tx, &event_id, &self.instances).await?;
        crate::search::document::store_text(
            &mut tx,
            crate::rewrite::Described::Event,
            &event_id,
            &self.description,
        )
        .await?;

        tx.commit().await?;

        // Which regions the event falls in, which both its point and its
        // area decide. A failure leaves the cache stale until the next
        // rebuild, rather than failing a save that has been committed.
        if let Err(e) = crate::region::refresh_event(&event_id).await {
            eprintln!("Region refresh for event {} failed: {e}", self.event_id);
        }

        Ok(())
    }

    #[tracing::instrument]
    async fn read_from_database(event_id: Self::DatabaseKey) -> Result<Self, anyhow::Error> {
        let event_id_str = event_id.to_string();

        // Read main event data from events table
        let event_row = sqlx::query!(
            r#"SELECT
                event_id, created, flagged, admin_notes, welcomed,
                page_creator_id, name, description, origin, presenter, url,
                image, image_credit, how_to_join, part_of, location_type,
                entirely_online, location_name, location_description, address,
                city, zip, state, country,
                ticketing_begins,
                outcomes_label, outcomes_link, circuit_id,
                AsGeoJSON(regions) as "regions: Option<String>",
                AsGeoJSON(point) as "point: Option<String>",
                exchange, reviewed as "reviewed: bool",
                facebook_event as "facebook_event: bool",
                facebook_event_url,
                facebook_event_requested as "facebook_event_requested: bool",
                also_online as "also_online: bool", ticket_url, cost, limited_to,
                published_at, admission, registration, guid,
                specific_audience as "specific_audience: bool",
                twitter_name, facebook_page, instagram_page, linkedin_page,
                legacy_id
            FROM events WHERE event_id = ?"#,
            event_id_str
        )
        .fetch_one(db())
        .await?;

        // Read page_editor_ids
        let page_editor_ids = sqlx::query!(
            "SELECT user_id FROM event_page_editors WHERE event_id = ? ORDER BY user_id",
            event_id_str
        )
        .fetch_all(db())
        .await?
        .into_iter()
        .map(|row| {
            row.user_id
                .parse::<Ulid>()
                .map_err(|e| anyhow::anyhow!("Invalid editor ULID: {}", e))
        })
        .collect::<Result<Vec<_>, _>>()?
        .into_boxed_slice();

        let tags = crate::event::read_tags(db(), &event_id_str).await?;
        let projects = crate::event::read_projects(db(), &event_id_str).await?;

        // Read contacts
        let contact_rows = sqlx::query!(
            "SELECT contact_id, role, name, affiliation, email, phone, address, url FROM event_contacts WHERE event_id = ?",
            event_id_str
        )
        .fetch_all(db())
        .await?;

        let mut contacts = Vec::new();
        for contact_row in contact_rows {
            let contact_id = contact_row
                .contact_id
                .parse::<Ulid>()
                .map_err(|e| anyhow::anyhow!("Invalid contact ULID: {}", e))?;
            let role = match contact_row.role.as_str() {
                "Manager" => crate::contact::ContactRole::Manager,
                "ContactPerson" => crate::contact::ContactRole::ContactPerson,
                "Technical" => crate::contact::ContactRole::Technical,
                "Notification" => crate::contact::ContactRole::Notification,
                _ => crate::contact::ContactRole::ContactPerson,
            };
            contacts.push(Contact {
                contact_id,
                role,
                name: contact_row.name,
                affiliation: contact_row.affiliation,
                email: contact_row.email,
                phone: contact_row.phone,
                address: contact_row.address,
                url: contact_row.url,
            });
        }

        let instances = crate::event::read_instances(db(), &event_id_str).await?;

        let formats = ChoiceValue::of_target(ChoiceList::EventFormat, &event_id_str).await?;
        let programs = ChoiceValue::of_target(ChoiceList::EventProgram, &event_id_str).await?;
        let venues = ChoiceValue::of_target(ChoiceList::EventVenue, &event_id_str).await?;
        let topics = ChoiceValue::of_target(ChoiceList::Topic, &event_id_str).await?;
        let audience = ChoiceValue::of_target(ChoiceList::Audience, &event_id_str).await?;
        let audience_groups =
            ChoiceValue::of_target(ChoiceList::AudienceGroup, &event_id_str).await?;

        Ok(EventAll {
            event_id,
            created: TimeString::try_from(event_row.created)
                .map_err(|e| anyhow::anyhow!("Invalid created TimeString: {}", e))?,
            flagged: event_row.flagged,
            admin_notes: event_row.admin_notes,
            welcomed: event_row.welcomed,
            page_creator_id: event_row
                .page_creator_id
                .parse::<Ulid>()
                .map_err(|e| anyhow::anyhow!("Invalid page_creator_id ULID: {}", e))?,
            page_editor_ids,
            event_last_editor: None,
            event_last_edited: None,
            scistarter_last_editor: None,
            scistarter_last_edited: None,
            name: event_row.name,
            tags,
            description: event_row.description,
            origin: event_row.origin,
            guid: event_row.guid,
            contacts: contacts.into_boxed_slice(),
            presenter: event_row.presenter,
            url: event_row.url,
            twitter_name: event_row.twitter_name,
            facebook_page: event_row.facebook_page,
            instagram_page: event_row.instagram_page,
            linkedin_page: event_row.linkedin_page,
            image: event_row.image,
            image_credit: event_row.image_credit,
            how_to_join: event_row.how_to_join,
            part_of: event_row
                .part_of
                .map(|s| {
                    s.parse::<Ulid>()
                        .map_err(|e| anyhow::anyhow!("Invalid part_of ULID: {}", e))
                })
                .transpose()?,
            projects,
            legacy_id: event_row.legacy_id,
            location_type: event_row.location_type,
            entirely_online: event_row.entirely_online,
            also_online: event_row.also_online,
            location_name: event_row.location_name,
            location_description: event_row.location_description,
            address: event_row.address,
            city: event_row.city,
            zip: event_row.zip,
            state: event_row.state,
            country: event_row.country,
            regions: event_row.regions.flatten(),
            point: event_row.point.flatten(),
            formats,
            programs,
            venues,
            topics,
            audience,
            audience_groups,
            specific_audience: event_row.specific_audience,
            ticketing_begins: event_row
                .ticketing_begins
                .map(|s| TimeString::try_from(s))
                .transpose()
                .map_err(|e| anyhow::anyhow!("Invalid ticketing_begins TimeString: {}", e))?,
            ticket_url: event_row.ticket_url,
            registration: Registration::parse(&event_row.registration),
            admission: Admission::parse(&event_row.admission),
            cost: event_row.cost,
            limited_to: event_row.limited_to,
            outcomes_label: event_row.outcomes_label,
            outcomes_link: event_row.outcomes_link,
            circuit_id: event_row.circuit_id,
            instances,
            exchange: event_row.exchange,
            reviewed: event_row.reviewed,
            published_at: event_row
                .published_at
                .map(TimeString::try_from)
                .transpose()
                .map_err(|e| anyhow::anyhow!("Invalid published_at TimeString: {}", e))?,
            facebook_event: FacebookEvent::from_columns(
                event_row.facebook_event,
                event_row.facebook_event_url,
                event_row.facebook_event_requested,
            ),
        })
    }
}
