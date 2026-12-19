use crate::{
    contact::{Contact, ContactRole},
    event::{EventStatus, facebook::FacebookEvent},
    peering::LoadStorePeered,
};
use anyhow::Error;
use common::timestring::TimeString;
use ulid::Ulid;

// Note: The `tags_text` database column is NOT included in EventFieldType
// as it's a computed field for FTS search optimization, not a real event field.
// Tags live in the event_tags table, written through `crate::event::write_tags`.

#[derive(Debug, serde::Serialize, serde::Deserialize)]
pub struct EventField {
    pub event_id: Ulid,
    pub field: EventFieldValue,
}

#[derive(Debug, serde::Serialize, serde::Deserialize, strum::EnumDiscriminants)]
#[strum_discriminants(name(EventFieldType), derive(serde::Serialize, serde::Deserialize))]
pub enum EventFieldValue {
    EventId(Ulid),
    Status(EventStatus),
    Created(TimeString),
    Flagged(bool),
    AdminNotes(String),
    Welcomed(bool),
    PageCreatorId(Ulid),
    Name(String),
    Description(String),
    Origin(String),
    Presenter(String),
    Url(String),
    Image(String),
    ImageCredit(String),
    TwitterName(String),
    FacebookPage(String),
    InstagramPage(String),
    LinkedinPage(String),
    HowToJoin(String),
    PartOf(Option<Ulid>),
    /// The projects people take part in the event through, in the order
    /// they were picked, replaced all together.
    Projects(Vec<Ulid>),
    LocationType(String),
    EntirelyOnline(bool),
    /// Whether an event held at its address can also be joined online. Never
    /// true of an event joined only online: saving either clears this.
    AlsoOnline(bool),
    LocationName(String),
    LocationDescription(String),
    Address(String),
    City(String),
    Zip(String),
    State(String),
    Country(String),
    /// The slugs of the event's formats, programs or campaigns, kinds of
    /// venue, topics and audiences, from the lists [`crate::choice`] keeps.
    Formats(std::collections::BTreeSet<String>),
    Programs(std::collections::BTreeSet<String>),
    Venues(std::collections::BTreeSet<String>),
    Topics(std::collections::BTreeSet<String>),
    Audience(std::collections::BTreeSet<String>),
    /// The slugs of the audiences an event for specific audiences is for;
    /// see `crate::audience`.
    AudienceGroups(std::collections::BTreeSet<String>),
    /// Whether the event is for specific audiences, rather than open to
    /// everyone.
    SpecificAudience(bool),
    TicketingBegins(Option<TimeString>),
    TicketUrl(String),
    Cost(String),
    OutcomesLabel(Option<String>),
    OutcomesLink(Option<String>),
    CircuitId(Option<String>),
    Point(Option<String>),
    Regions(Option<String>),
    Contacts(Box<[Contact]>),
    PageEditorIds(Box<[Ulid]>),
    Reviewed(bool),
    /// When the event was first made public; see `crate::submission`.
    PublishedAt(Option<TimeString>),
    FacebookEvent(FacebookEvent),
    /// More about who the event is for, in the organizer's words.
    LimitedTo(String),
    /// The event's dates, replaced all together.
    Instances(Box<[crate::event::EventInstance]>),
    /// The event's tags, replaced all together; see `crate::tag`.
    Tags(indexmap::IndexSet<common::insensitivestring::InsensitiveString>),
    /// Where the event is held, saved all together; see
    /// `crate::event::location`.
    Location(crate::event::location::EventLocation),
    /// Whether admission is free, paid or a suggested donation, with the
    /// price, saved together; see `crate::event::admission`.
    Admission(crate::event::admission::EventAdmission),
    /// Whether people must register, where, and when registration opens,
    /// saved together; see `crate::event::registration`.
    Registration(crate::event::registration::EventRegistration),
}

impl EventFieldValue {
    /// Whether this is a part of the event's address, a change to which
    /// moves its point ([`crate::geocode::repin_event`]).
    pub fn is_address_part(&self) -> bool {
        matches!(
            self,
            EventFieldValue::Address(_)
                | EventFieldValue::City(_)
                | EventFieldValue::State(_)
                | EventFieldValue::Zip(_)
                | EventFieldValue::Country(_)
        )
    }

    /// More about who the event is for, as an editor gave it, as it is
    /// kept: without the space around it.
    pub fn limited_to(group: &str) -> Self {
        EventFieldValue::LimitedTo(group.trim().to_string())
    }

    /// The field holding the slugs an event picks from `list`, or `None` for
    /// a list events pick nothing from.
    pub fn choices(
        list: crate::choice::ChoiceList,
        slugs: std::collections::BTreeSet<String>,
    ) -> Option<Self> {
        use crate::choice::ChoiceList;

        Some(match list {
            ChoiceList::EventFormat => EventFieldValue::Formats(slugs),
            ChoiceList::EventProgram => EventFieldValue::Programs(slugs),
            ChoiceList::EventVenue => EventFieldValue::Venues(slugs),
            ChoiceList::Topic => EventFieldValue::Topics(slugs),
            ChoiceList::Audience => EventFieldValue::Audience(slugs),
            ChoiceList::AudienceGroup => EventFieldValue::AudienceGroups(slugs),
            ChoiceList::Activity => return None,
        })
    }
}

impl EventField {
    /// Create a new EventField with the given event_id and field value
    pub fn new(event_id: Ulid, field: EventFieldValue) -> Self {
        Self { event_id, field }
    }

    #[tracing::instrument]
    pub fn field_type(&self) -> EventFieldType {
        match &self.field {
            EventFieldValue::EventId(_) => EventFieldType::EventId,
            EventFieldValue::Status(_) => EventFieldType::Status,
            EventFieldValue::Created(_) => EventFieldType::Created,
            EventFieldValue::Flagged(_) => EventFieldType::Flagged,
            EventFieldValue::AdminNotes(_) => EventFieldType::AdminNotes,
            EventFieldValue::Welcomed(_) => EventFieldType::Welcomed,
            EventFieldValue::PageCreatorId(_) => EventFieldType::PageCreatorId,
            EventFieldValue::Name(_) => EventFieldType::Name,
            EventFieldValue::Description(_) => EventFieldType::Description,
            EventFieldValue::Origin(_) => EventFieldType::Origin,
            EventFieldValue::Presenter(_) => EventFieldType::Presenter,
            EventFieldValue::Url(_) => EventFieldType::Url,
            EventFieldValue::Image(_) => EventFieldType::Image,
            EventFieldValue::ImageCredit(_) => EventFieldType::ImageCredit,
            EventFieldValue::TwitterName(_) => EventFieldType::TwitterName,
            EventFieldValue::FacebookPage(_) => EventFieldType::FacebookPage,
            EventFieldValue::InstagramPage(_) => EventFieldType::InstagramPage,
            EventFieldValue::LinkedinPage(_) => EventFieldType::LinkedinPage,
            EventFieldValue::HowToJoin(_) => EventFieldType::HowToJoin,
            EventFieldValue::PartOf(_) => EventFieldType::PartOf,
            EventFieldValue::Projects(_) => EventFieldType::Projects,
            EventFieldValue::LocationType(_) => EventFieldType::LocationType,
            EventFieldValue::EntirelyOnline(_) => EventFieldType::EntirelyOnline,
            EventFieldValue::AlsoOnline(_) => EventFieldType::AlsoOnline,
            EventFieldValue::LocationName(_) => EventFieldType::LocationName,
            EventFieldValue::LocationDescription(_) => EventFieldType::LocationDescription,
            EventFieldValue::Address(_) => EventFieldType::Address,
            EventFieldValue::City(_) => EventFieldType::City,
            EventFieldValue::Zip(_) => EventFieldType::Zip,
            EventFieldValue::State(_) => EventFieldType::State,
            EventFieldValue::Country(_) => EventFieldType::Country,
            EventFieldValue::Formats(_) => EventFieldType::Formats,
            EventFieldValue::Programs(_) => EventFieldType::Programs,
            EventFieldValue::Venues(_) => EventFieldType::Venues,
            EventFieldValue::Topics(_) => EventFieldType::Topics,
            EventFieldValue::Audience(_) => EventFieldType::Audience,
            EventFieldValue::AudienceGroups(_) => EventFieldType::AudienceGroups,
            EventFieldValue::SpecificAudience(_) => EventFieldType::SpecificAudience,
            EventFieldValue::TicketingBegins(_) => EventFieldType::TicketingBegins,
            EventFieldValue::TicketUrl(_) => EventFieldType::TicketUrl,
            EventFieldValue::Cost(_) => EventFieldType::Cost,
            EventFieldValue::LimitedTo(_) => EventFieldType::LimitedTo,
            EventFieldValue::Instances(_) => EventFieldType::Instances,
            EventFieldValue::Tags(_) => EventFieldType::Tags,
            EventFieldValue::Location(_) => EventFieldType::Location,
            EventFieldValue::Admission(_) => EventFieldType::Admission,
            EventFieldValue::Registration(_) => EventFieldType::Registration,
            EventFieldValue::OutcomesLabel(_) => EventFieldType::OutcomesLabel,
            EventFieldValue::OutcomesLink(_) => EventFieldType::OutcomesLink,
            EventFieldValue::CircuitId(_) => EventFieldType::CircuitId,
            EventFieldValue::Point(_) => EventFieldType::Point,
            EventFieldValue::Regions(_) => EventFieldType::Regions,
            EventFieldValue::Contacts(_) => EventFieldType::Contacts,
            EventFieldValue::PageEditorIds(_) => EventFieldType::PageEditorIds,
            EventFieldValue::Reviewed(_) => EventFieldType::Reviewed,
            EventFieldValue::PublishedAt(_) => EventFieldType::PublishedAt,
            EventFieldValue::FacebookEvent(_) => EventFieldType::FacebookEvent,
        }
    }

    /// Replace the event's contact list. Mirrors how `EventAll` persists
    /// `event_contacts` (delete-then-reinsert, atomically).
    async fn save_contacts(&self, contacts: &[Contact]) -> Result<(), Error> {
        use common::shared::db;
        use common::transaction::Immediate;

        let event_id = self.event_id.to_string();
        let mut tx = Immediate::begin_with_retry(db(), None, None).await?;

        sqlx::query!(r#"delete from event_contacts where event_id = ?"#, event_id)
            .execute(&mut tx)
            .await?;

        for contact in contacts {
            let contact_id = contact.contact_id.to_string();
            sqlx::query!(
                r#"insert into event_contacts (
                  "contact_id", "event_id", "role", "name",
                  "affiliation", "email", "phone", "address", "url"
                ) values (?, ?, ?, ?, ?, ?, ?, ?, ?)"#,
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

        tx.commit().await?;
        Ok(())
    }

    async fn read_contacts(event_id: Ulid) -> Result<Self, Error> {
        use common::shared::db;

        let event_id_str = event_id.to_string();
        let rows = sqlx::query!(
            r#"SELECT contact_id, role, name, affiliation, email, phone, address, url
               FROM event_contacts WHERE event_id = ? ORDER BY role"#,
            event_id_str
        )
        .fetch_all(db())
        .await?;

        let mut contacts = Vec::with_capacity(rows.len());
        for row in rows {
            let contact_id = row
                .contact_id
                .parse::<Ulid>()
                .map_err(|e| anyhow::anyhow!("Invalid contact ULID: {e}"))?;
            let role = match row.role.as_str() {
                "Manager" => ContactRole::Manager,
                "ContactPerson" => ContactRole::ContactPerson,
                "Technical" => ContactRole::Technical,
                "Notification" => ContactRole::Notification,
                _ => ContactRole::ContactPerson,
            };
            contacts.push(Contact {
                contact_id,
                role,
                name: row.name,
                affiliation: row.affiliation,
                email: row.email,
                phone: row.phone,
                address: row.address,
                url: row.url,
            });
        }

        Ok(EventField::new(
            event_id,
            EventFieldValue::Contacts(contacts.into_boxed_slice()),
        ))
    }

    /// Replace the event's non-staff page editors (managers).
    async fn save_page_editor_ids(&self, ids: &[Ulid]) -> Result<(), Error> {
        use common::shared::db;
        use common::transaction::Immediate;

        let event_id = self.event_id.to_string();
        let mut tx = Immediate::begin_with_retry(db(), None, None).await?;

        sqlx::query!(
            r#"delete from event_page_editors where event_id = ?"#,
            event_id
        )
        .execute(&mut tx)
        .await?;

        for user_id in ids {
            let user_id = user_id.to_string();
            sqlx::query!(
                r#"insert into event_page_editors ("event_id", "user_id") values (?, ?)"#,
                event_id,
                user_id,
            )
            .execute(&mut tx)
            .await?;
        }

        tx.commit().await?;
        Ok(())
    }

    async fn read_page_editor_ids(event_id: Ulid) -> Result<Self, Error> {
        use common::shared::db;

        let event_id_str = event_id.to_string();
        let rows = sqlx::query!(
            r#"SELECT user_id FROM event_page_editors WHERE event_id = ? ORDER BY user_id"#,
            event_id_str
        )
        .fetch_all(db())
        .await?;

        let mut ids = Vec::with_capacity(rows.len());
        for row in rows {
            ids.push(
                row.user_id
                    .parse::<Ulid>()
                    .map_err(|e| anyhow::anyhow!("Invalid editor ULID: {e}"))?,
            );
        }

        Ok(EventField::new(
            event_id,
            EventFieldValue::PageEditorIds(ids.into_boxed_slice()),
        ))
    }

    // Helper functions for database operations
    async fn save_status(&self, status: &EventStatus) -> Result<(), Error> {
        use common::shared::db;

        let event_id_str = self.event_id.to_string();
        let status_str = match status {
            EventStatus::Active => "Active",
            EventStatus::Cancelled => "Cancelled",
            EventStatus::Expired => "Expired",
        };

        sqlx::query!(
            "UPDATE events SET status = ? WHERE event_id = ?",
            status_str,
            event_id_str
        )
        .execute(db())
        .await?;

        Ok(())
    }

    async fn save_created(&self, created: &TimeString) -> Result<(), Error> {
        use common::shared::db;

        let event_id_str = self.event_id.to_string();
        let created_str = created.to_string();
        sqlx::query!(
            "UPDATE events SET created = ? WHERE event_id = ?",
            created_str,
            event_id_str
        )
        .execute(db())
        .await?;

        Ok(())
    }

    async fn save_published_at(&self, published_at: &Option<TimeString>) -> Result<(), Error> {
        use common::shared::db;

        let event_id_str = self.event_id.to_string();
        sqlx::query!(
            "UPDATE events SET published_at = ? WHERE event_id = ?",
            published_at,
            event_id_str
        )
        .execute(db())
        .await?;

        Ok(())
    }

    async fn save_reviewed(&self, reviewed: &bool) -> Result<(), Error> {
        use common::shared::db;

        let event_id_str = self.event_id.to_string();
        sqlx::query!(
            "UPDATE events SET reviewed = ? WHERE event_id = ?",
            reviewed,
            event_id_str
        )
        .execute(db())
        .await?;

        Ok(())
    }

    /// The three columns are written together, so the check constraints
    /// that tie each follow-up to its answer hold at every step.
    async fn save_facebook_event(&self, facebook_event: &FacebookEvent) -> Result<(), Error> {
        use common::shared::db;

        let event_id_str = self.event_id.to_string();
        let has = facebook_event.has();
        let url = facebook_event.url();
        let requested = facebook_event.create_requested();
        sqlx::query!(
            r#"UPDATE events
               SET facebook_event = ?, facebook_event_url = ?, facebook_event_requested = ?
               WHERE event_id = ?"#,
            has,
            url,
            requested,
            event_id_str
        )
        .execute(db())
        .await?;

        Ok(())
    }

    async fn save_flagged(&self, flagged: &bool) -> Result<(), Error> {
        use common::shared::db;

        let event_id_str = self.event_id.to_string();
        sqlx::query!(
            "UPDATE events SET flagged = ? WHERE event_id = ?",
            flagged,
            event_id_str
        )
        .execute(db())
        .await?;

        Ok(())
    }

    async fn save_admin_notes(&self, notes: &str) -> Result<(), Error> {
        use common::shared::db;

        let event_id_str = self.event_id.to_string();
        sqlx::query!(
            "UPDATE events SET admin_notes = ? WHERE event_id = ?",
            notes,
            event_id_str
        )
        .execute(db())
        .await?;

        Ok(())
    }

    async fn save_welcomed(&self, welcomed: &bool) -> Result<(), Error> {
        use common::shared::db;

        let event_id_str = self.event_id.to_string();
        sqlx::query!(
            "UPDATE events SET welcomed = ? WHERE event_id = ?",
            welcomed,
            event_id_str
        )
        .execute(db())
        .await?;

        Ok(())
    }

    async fn save_page_creator_id(&self, creator_id: &Ulid) -> Result<(), Error> {
        use common::shared::db;

        let event_id_str = self.event_id.to_string();
        let creator_id_str = creator_id.to_string();
        sqlx::query!(
            "UPDATE events SET page_creator_id = ? WHERE event_id = ?",
            creator_id_str,
            event_id_str
        )
        .execute(db())
        .await?;

        Ok(())
    }

    async fn save_name(&self, name: &str) -> Result<(), Error> {
        use common::shared::db;

        let event_id_str = self.event_id.to_string();
        sqlx::query!(
            "UPDATE events SET name = ? WHERE event_id = ?",
            name,
            event_id_str
        )
        .execute(db())
        .await?;

        Ok(())
    }

    async fn save_description(&self, description: &str) -> Result<(), Error> {
        use common::shared::db;

        let event_id_str = self.event_id.to_string();
        sqlx::query!(
            "UPDATE events SET description = ? WHERE event_id = ?",
            description,
            event_id_str
        )
        .execute(db())
        .await?;
        crate::search::document::store_text(
            db(),
            crate::rewrite::Described::Event,
            &event_id_str,
            description,
        )
        .await?;

        Ok(())
    }

    async fn save_origin(&self, origin: &str) -> Result<(), Error> {
        use common::shared::db;

        let event_id_str = self.event_id.to_string();
        sqlx::query!(
            "UPDATE events SET origin = ? WHERE event_id = ?",
            origin,
            event_id_str
        )
        .execute(db())
        .await?;

        Ok(())
    }

    async fn save_presenter(&self, presenter: &str) -> Result<(), Error> {
        use common::shared::db;

        let event_id_str = self.event_id.to_string();
        sqlx::query!(
            "UPDATE events SET presenter = ? WHERE event_id = ?",
            presenter,
            event_id_str
        )
        .execute(db())
        .await?;

        Ok(())
    }

    async fn save_url(&self, url: &str) -> Result<(), Error> {
        use common::shared::db;

        let event_id_str = self.event_id.to_string();
        sqlx::query!(
            "UPDATE events SET url = ? WHERE event_id = ?",
            url,
            event_id_str
        )
        .execute(db())
        .await?;

        Ok(())
    }

    async fn save_image(&self, image: &str) -> Result<(), Error> {
        use common::shared::db;

        let event_id_str = self.event_id.to_string();
        sqlx::query!(
            "UPDATE events SET image = ? WHERE event_id = ?",
            image,
            event_id_str
        )
        .execute(db())
        .await?;

        Ok(())
    }

    async fn save_twitter_name(&self, twitter_name: &str) -> Result<(), Error> {
        use common::shared::db;

        let event_id_str = self.event_id.to_string();
        sqlx::query!(
            "UPDATE events SET twitter_name = ? WHERE event_id = ?",
            twitter_name,
            event_id_str
        )
        .execute(db())
        .await?;

        Ok(())
    }

    async fn save_facebook_page(&self, facebook_page: &str) -> Result<(), Error> {
        use common::shared::db;

        let event_id_str = self.event_id.to_string();
        sqlx::query!(
            "UPDATE events SET facebook_page = ? WHERE event_id = ?",
            facebook_page,
            event_id_str
        )
        .execute(db())
        .await?;

        Ok(())
    }

    async fn save_instagram_page(&self, instagram_page: &str) -> Result<(), Error> {
        use common::shared::db;

        let event_id_str = self.event_id.to_string();
        sqlx::query!(
            "UPDATE events SET instagram_page = ? WHERE event_id = ?",
            instagram_page,
            event_id_str
        )
        .execute(db())
        .await?;

        Ok(())
    }

    async fn save_linkedin_page(&self, linkedin_page: &str) -> Result<(), Error> {
        use common::shared::db;

        let event_id_str = self.event_id.to_string();
        sqlx::query!(
            "UPDATE events SET linkedin_page = ? WHERE event_id = ?",
            linkedin_page,
            event_id_str
        )
        .execute(db())
        .await?;

        Ok(())
    }

    async fn save_image_credit(&self, image_credit: &str) -> Result<(), Error> {
        use common::shared::db;

        let event_id_str = self.event_id.to_string();
        sqlx::query!(
            "UPDATE events SET image_credit = ? WHERE event_id = ?",
            image_credit,
            event_id_str
        )
        .execute(db())
        .await?;

        Ok(())
    }

    async fn save_how_to_join(&self, how_to_join: &str) -> Result<(), Error> {
        use common::shared::db;

        let event_id_str = self.event_id.to_string();
        sqlx::query!(
            "UPDATE events SET how_to_join = ? WHERE event_id = ?",
            how_to_join,
            event_id_str
        )
        .execute(db())
        .await?;

        Ok(())
    }

    async fn save_part_of(&self, part_of: &Option<Ulid>) -> Result<(), Error> {
        use common::shared::db;

        let event_id_str = self.event_id.to_string();
        let part_of_str = part_of.map(|u| u.to_string());
        sqlx::query!(
            "UPDATE events SET part_of = ? WHERE event_id = ?",
            part_of_str,
            event_id_str
        )
        .execute(db())
        .await?;

        Ok(())
    }

    async fn save_location_type(&self, location_type: &str) -> Result<(), Error> {
        use common::shared::db;

        let event_id_str = self.event_id.to_string();
        sqlx::query!(
            "UPDATE events SET location_type = ? WHERE event_id = ?",
            location_type,
            event_id_str
        )
        .execute(db())
        .await?;

        // A global event's geometry places it in no region.
        crate::region::refresh_event(&event_id_str).await?;

        Ok(())
    }

    /// An event joined only online is not also joined online besides.
    async fn save_entirely_online(&self, entirely_online: &bool) -> Result<(), Error> {
        use common::shared::db;

        let event_id_str = self.event_id.to_string();
        sqlx::query!(
            r#"UPDATE events SET entirely_online = ?1, also_online = also_online AND NOT ?1
               WHERE event_id = ?2"#,
            entirely_online,
            event_id_str
        )
        .execute(db())
        .await?;

        Ok(())
    }

    /// Kept false for an event joined only online.
    async fn save_also_online(&self, also_online: &bool) -> Result<(), Error> {
        use common::shared::db;

        let event_id_str = self.event_id.to_string();
        sqlx::query!(
            r#"UPDATE events SET also_online = ? AND NOT entirely_online WHERE event_id = ?"#,
            also_online,
            event_id_str
        )
        .execute(db())
        .await?;

        Ok(())
    }

    async fn save_ticket_url(&self, ticket_url: &str) -> Result<(), Error> {
        use common::shared::db;

        let event_id_str = self.event_id.to_string();
        sqlx::query!(
            "UPDATE events SET ticket_url = ? WHERE event_id = ?",
            ticket_url,
            event_id_str
        )
        .execute(db())
        .await?;

        Ok(())
    }

    async fn save_cost(&self, cost: &str) -> Result<(), Error> {
        use common::shared::db;

        let event_id_str = self.event_id.to_string();
        sqlx::query!(
            "UPDATE events SET cost = ? WHERE event_id = ?",
            cost,
            event_id_str
        )
        .execute(db())
        .await?;

        Ok(())
    }

    async fn save_instances(&self, instances: &[crate::event::EventInstance]) -> Result<(), Error> {
        use common::shared::db;
        use common::transaction::Immediate;

        let mut tx = Immediate::begin_with_retry(db(), None, None).await?;
        crate::event::write_instances(&mut tx, &self.event_id.to_string(), instances).await?;
        tx.commit().await?;
        Ok(())
    }

    async fn save_projects(&self, projects: &[Ulid]) -> Result<(), Error> {
        use common::shared::db;
        use common::transaction::Immediate;

        let mut tx = Immediate::begin_with_retry(db(), None, None).await?;
        crate::event::write_projects(&mut tx, &self.event_id.to_string(), projects).await?;
        tx.commit().await?;
        Ok(())
    }

    async fn save_tags(
        &self,
        tags: &indexmap::IndexSet<common::insensitivestring::InsensitiveString>,
    ) -> Result<(), Error> {
        use common::shared::db;
        use common::transaction::Immediate;

        let mut tx = Immediate::begin_with_retry(db(), None, None).await?;
        crate::event::write_tags(&mut tx, &self.event_id.to_string(), tags).await?;
        tx.commit().await?;
        Ok(())
    }

    async fn save_specific_audience(&self, specific: bool) -> Result<(), Error> {
        use common::shared::db;

        let event_id_str = self.event_id.to_string();
        sqlx::query!(
            "UPDATE events SET specific_audience = ? WHERE event_id = ?",
            specific,
            event_id_str
        )
        .execute(db())
        .await?;

        Ok(())
    }

    async fn save_limited_to(&self, limited_to: &str) -> Result<(), Error> {
        use common::shared::db;

        let event_id_str = self.event_id.to_string();
        sqlx::query!(
            "UPDATE events SET limited_to = ? WHERE event_id = ?",
            limited_to,
            event_id_str
        )
        .execute(db())
        .await?;

        Ok(())
    }

    // Location and remaining fields
    async fn save_location_name(&self, location_name: &str) -> Result<(), Error> {
        use common::shared::db;
        let event_id_str = self.event_id.to_string();
        sqlx::query!(
            "UPDATE events SET location_name = ? WHERE event_id = ?",
            location_name,
            event_id_str
        )
        .execute(db())
        .await?;
        Ok(())
    }

    async fn save_location_description(&self, location_description: &str) -> Result<(), Error> {
        use common::shared::db;
        let event_id_str = self.event_id.to_string();
        sqlx::query!(
            "UPDATE events SET location_description = ? WHERE event_id = ?",
            location_description,
            event_id_str
        )
        .execute(db())
        .await?;
        Ok(())
    }

    async fn save_address(&self, address: &str) -> Result<(), Error> {
        use common::shared::db;
        let event_id_str = self.event_id.to_string();
        sqlx::query!(
            "UPDATE events SET address = ? WHERE event_id = ?",
            address,
            event_id_str
        )
        .execute(db())
        .await?;
        Ok(())
    }

    async fn save_city(&self, city: &str) -> Result<(), Error> {
        use common::shared::db;
        let event_id_str = self.event_id.to_string();
        sqlx::query!(
            "UPDATE events SET city = ? WHERE event_id = ?",
            city,
            event_id_str
        )
        .execute(db())
        .await?;
        Ok(())
    }

    async fn save_zip(&self, zip: &str) -> Result<(), Error> {
        use common::shared::db;
        let event_id_str = self.event_id.to_string();
        sqlx::query!(
            "UPDATE events SET zip = ? WHERE event_id = ?",
            zip,
            event_id_str
        )
        .execute(db())
        .await?;
        Ok(())
    }

    async fn save_state(&self, state: &str) -> Result<(), Error> {
        use common::shared::db;
        let event_id_str = self.event_id.to_string();
        sqlx::query!(
            "UPDATE events SET state = ? WHERE event_id = ?",
            state,
            event_id_str
        )
        .execute(db())
        .await?;
        Ok(())
    }

    async fn save_country(&self, country: &str) -> Result<(), Error> {
        use common::shared::db;
        let event_id_str = self.event_id.to_string();
        sqlx::query!(
            "UPDATE events SET country = ? WHERE event_id = ?",
            country,
            event_id_str
        )
        .execute(db())
        .await?;
        Ok(())
    }

    async fn save_choices(
        &self,
        list: crate::choice::ChoiceList,
        slugs: &std::collections::BTreeSet<String>,
    ) -> Result<(), Error> {
        use common::shared::db;
        use common::transaction::Immediate;

        let event_id = self.event_id.to_string();
        let mut tx = Immediate::begin_with_retry(db(), None, None).await?;
        crate::choice::assign(&mut tx, &event_id, list, slugs).await?;
        tx.commit().await?;
        Ok(())
    }

    async fn save_ticketing_begins(
        &self,
        ticketing_begins: &Option<TimeString>,
    ) -> Result<(), Error> {
        use common::shared::db;
        let event_id_str = self.event_id.to_string();
        let ticketing_str = ticketing_begins.as_ref().map(|ts| ts.to_string());
        sqlx::query!(
            "UPDATE events SET ticketing_begins = ? WHERE event_id = ?",
            ticketing_str,
            event_id_str
        )
        .execute(db())
        .await?;
        Ok(())
    }

    async fn save_outcomes_label(&self, outcomes_label: &Option<String>) -> Result<(), Error> {
        use common::shared::db;
        let event_id_str = self.event_id.to_string();
        sqlx::query!(
            "UPDATE events SET outcomes_label = ? WHERE event_id = ?",
            outcomes_label,
            event_id_str
        )
        .execute(db())
        .await?;
        Ok(())
    }

    async fn save_outcomes_link(&self, outcomes_link: &Option<String>) -> Result<(), Error> {
        use common::shared::db;
        let event_id_str = self.event_id.to_string();
        sqlx::query!(
            "UPDATE events SET outcomes_link = ? WHERE event_id = ?",
            outcomes_link,
            event_id_str
        )
        .execute(db())
        .await?;
        Ok(())
    }

    async fn save_circuit_id(&self, circuit_id: &Option<String>) -> Result<(), Error> {
        use common::shared::db;
        let event_id_str = self.event_id.to_string();
        sqlx::query!(
            "UPDATE events SET circuit_id = ? WHERE event_id = ?",
            circuit_id,
            event_id_str
        )
        .execute(db())
        .await?;
        Ok(())
    }

    async fn save_point(&self, point: &Option<String>) -> Result<(), Error> {
        use common::shared::db;
        let event_id_str = self.event_id.to_string();
        sqlx::query!(
            r#"UPDATE events SET point = case
            when ?1 is null then null
            when substr(?1, 1, 1) == '{' and substr(?1, -1, 1) == '}' then SetSRID(GeomFromGeoJSON(?1), 4326)
            else GeomFromEWKT(?1)
        end WHERE event_id = ?2"#,
            point,
            event_id_str
        )
        .execute(db())
        .await?;

        crate::region::refresh_event(&event_id_str).await?;

        Ok(())
    }

    async fn save_regions(&self, regions: &Option<String>) -> Result<(), Error> {
        use common::shared::db;
        let event_id_str = self.event_id.to_string();
        sqlx::query!(
            r#"UPDATE events SET regions = case
            when ?1 is null then null
            when substr(?1, 1, 1) == '{' and substr(?1, -1, 1) == '}' then SetSRID(GeomFromGeoJSON(?1), 4326)
            else GeomFromEWKT(?1)
        end WHERE event_id = ?2"#,
            regions,
            event_id_str
        )
        .execute(db())
        .await?;

        crate::region::refresh_event(&event_id_str).await?;

        Ok(())
    }

    // Helper functions for reading from database
    async fn read_status(event_id: Ulid) -> Result<Self, Error> {
        use common::shared::db;

        let event_id_str = event_id.to_string();
        let status_str =
            sqlx::query_scalar!("SELECT status FROM events WHERE event_id = ?", event_id_str)
                .fetch_one(db())
                .await?;

        let status = match status_str.as_str() {
            "Active" => EventStatus::Active,
            "Cancelled" => EventStatus::Cancelled,
            "Expired" => EventStatus::Expired,
            _ => EventStatus::Active, // Default fallback
        };

        Ok(EventField::new(event_id, EventFieldValue::Status(status)))
    }

    // Read helpers for all other field types
    async fn read_created(event_id: Ulid) -> Result<Self, Error> {
        use common::shared::db;
        let event_id_str = event_id.to_string();
        let created_str = sqlx::query_scalar!(
            "SELECT created FROM events WHERE event_id = ?",
            event_id_str
        )
        .fetch_one(db())
        .await?;
        let created = TimeString::try_from(created_str)?;
        Ok(EventField::new(event_id, EventFieldValue::Created(created)))
    }

    async fn read_published_at(event_id: Ulid) -> Result<Self, Error> {
        use common::shared::db;
        let event_id_str = event_id.to_string();
        let published_at = sqlx::query_scalar!(
            "SELECT published_at FROM events WHERE event_id = ?",
            event_id_str
        )
        .fetch_one(db())
        .await?
        .map(TimeString::try_from)
        .transpose()?;
        Ok(EventField::new(
            event_id,
            EventFieldValue::PublishedAt(published_at),
        ))
    }

    async fn read_reviewed(event_id: Ulid) -> Result<Self, Error> {
        use common::shared::db;
        let event_id_str = event_id.to_string();
        let reviewed = sqlx::query_scalar!(
            r#"SELECT reviewed as "reviewed: bool" FROM events WHERE event_id = ?"#,
            event_id_str
        )
        .fetch_one(db())
        .await?;
        Ok(EventField::new(
            event_id,
            EventFieldValue::Reviewed(reviewed),
        ))
    }

    async fn read_facebook_event(event_id: Ulid) -> Result<Self, Error> {
        use common::shared::db;
        let event_id_str = event_id.to_string();
        let row = sqlx::query!(
            r#"SELECT facebook_event as "facebook_event: bool",
                      facebook_event_url,
                      facebook_event_requested as "facebook_event_requested: bool"
               FROM events WHERE event_id = ?"#,
            event_id_str
        )
        .fetch_one(db())
        .await?;
        Ok(EventField::new(
            event_id,
            EventFieldValue::FacebookEvent(FacebookEvent::from_columns(
                row.facebook_event,
                row.facebook_event_url,
                row.facebook_event_requested,
            )),
        ))
    }

    async fn read_flagged(event_id: Ulid) -> Result<Self, Error> {
        use common::shared::db;
        let event_id_str = event_id.to_string();
        let flagged = sqlx::query_scalar!(
            "SELECT flagged FROM events WHERE event_id = ?",
            event_id_str
        )
        .fetch_one(db())
        .await?;
        Ok(EventField::new(event_id, EventFieldValue::Flagged(flagged)))
    }

    async fn read_admin_notes(event_id: Ulid) -> Result<Self, Error> {
        use common::shared::db;
        let event_id_str = event_id.to_string();
        let admin_notes = sqlx::query_scalar!(
            "SELECT admin_notes FROM events WHERE event_id = ?",
            event_id_str
        )
        .fetch_one(db())
        .await?;
        Ok(EventField::new(
            event_id,
            EventFieldValue::AdminNotes(admin_notes),
        ))
    }

    async fn read_welcomed(event_id: Ulid) -> Result<Self, Error> {
        use common::shared::db;
        let event_id_str = event_id.to_string();
        let welcomed = sqlx::query_scalar!(
            "SELECT welcomed FROM events WHERE event_id = ?",
            event_id_str
        )
        .fetch_one(db())
        .await?;
        Ok(EventField::new(
            event_id,
            EventFieldValue::Welcomed(welcomed),
        ))
    }

    async fn read_page_creator_id(event_id: Ulid) -> Result<Self, Error> {
        use common::shared::db;
        let event_id_str = event_id.to_string();
        let creator_id_str = sqlx::query_scalar!(
            "SELECT page_creator_id FROM events WHERE event_id = ?",
            event_id_str
        )
        .fetch_one(db())
        .await?;
        let creator_id = creator_id_str.parse::<Ulid>()?;
        Ok(EventField::new(
            event_id,
            EventFieldValue::PageCreatorId(creator_id),
        ))
    }

    async fn read_name(event_id: Ulid) -> Result<Self, Error> {
        use common::shared::db;
        let event_id_str = event_id.to_string();
        let name = sqlx::query_scalar!("SELECT name FROM events WHERE event_id = ?", event_id_str)
            .fetch_one(db())
            .await?;
        Ok(EventField::new(event_id, EventFieldValue::Name(name)))
    }

    async fn read_description(event_id: Ulid) -> Result<Self, Error> {
        use common::shared::db;
        let event_id_str = event_id.to_string();
        let description = sqlx::query_scalar!(
            "SELECT description FROM events WHERE event_id = ?",
            event_id_str
        )
        .fetch_one(db())
        .await?;
        Ok(EventField::new(
            event_id,
            EventFieldValue::Description(description),
        ))
    }

    async fn read_origin(event_id: Ulid) -> Result<Self, Error> {
        use common::shared::db;
        let event_id_str = event_id.to_string();
        let origin =
            sqlx::query_scalar!("SELECT origin FROM events WHERE event_id = ?", event_id_str)
                .fetch_one(db())
                .await?;
        Ok(EventField::new(event_id, EventFieldValue::Origin(origin)))
    }

    async fn read_presenter(event_id: Ulid) -> Result<Self, Error> {
        use common::shared::db;
        let event_id_str = event_id.to_string();
        let presenter = sqlx::query_scalar!(
            "SELECT presenter FROM events WHERE event_id = ?",
            event_id_str
        )
        .fetch_one(db())
        .await?;
        Ok(EventField::new(
            event_id,
            EventFieldValue::Presenter(presenter),
        ))
    }

    async fn read_url(event_id: Ulid) -> Result<Self, Error> {
        use common::shared::db;
        let event_id_str = event_id.to_string();
        let url = sqlx::query_scalar!("SELECT url FROM events WHERE event_id = ?", event_id_str)
            .fetch_one(db())
            .await?;
        Ok(EventField::new(event_id, EventFieldValue::Url(url)))
    }

    async fn read_image(event_id: Ulid) -> Result<Self, Error> {
        use common::shared::db;
        let event_id_str = event_id.to_string();
        let image =
            sqlx::query_scalar!("SELECT image FROM events WHERE event_id = ?", event_id_str)
                .fetch_one(db())
                .await?;
        Ok(EventField::new(event_id, EventFieldValue::Image(image)))
    }

    async fn read_twitter_name(event_id: Ulid) -> Result<Self, Error> {
        use common::shared::db;
        let event_id_str = event_id.to_string();
        let twitter_name = sqlx::query_scalar!(
            "SELECT twitter_name FROM events WHERE event_id = ?",
            event_id_str
        )
        .fetch_one(db())
        .await?;
        Ok(EventField::new(
            event_id,
            EventFieldValue::TwitterName(twitter_name),
        ))
    }

    async fn read_facebook_page(event_id: Ulid) -> Result<Self, Error> {
        use common::shared::db;
        let event_id_str = event_id.to_string();
        let facebook_page = sqlx::query_scalar!(
            "SELECT facebook_page FROM events WHERE event_id = ?",
            event_id_str
        )
        .fetch_one(db())
        .await?;
        Ok(EventField::new(
            event_id,
            EventFieldValue::FacebookPage(facebook_page),
        ))
    }

    async fn read_instagram_page(event_id: Ulid) -> Result<Self, Error> {
        use common::shared::db;
        let event_id_str = event_id.to_string();
        let instagram_page = sqlx::query_scalar!(
            "SELECT instagram_page FROM events WHERE event_id = ?",
            event_id_str
        )
        .fetch_one(db())
        .await?;
        Ok(EventField::new(
            event_id,
            EventFieldValue::InstagramPage(instagram_page),
        ))
    }

    async fn read_linkedin_page(event_id: Ulid) -> Result<Self, Error> {
        use common::shared::db;
        let event_id_str = event_id.to_string();
        let linkedin_page = sqlx::query_scalar!(
            "SELECT linkedin_page FROM events WHERE event_id = ?",
            event_id_str
        )
        .fetch_one(db())
        .await?;
        Ok(EventField::new(
            event_id,
            EventFieldValue::LinkedinPage(linkedin_page),
        ))
    }

    async fn read_image_credit(event_id: Ulid) -> Result<Self, Error> {
        use common::shared::db;
        let event_id_str = event_id.to_string();
        let image_credit = sqlx::query_scalar!(
            "SELECT image_credit FROM events WHERE event_id = ?",
            event_id_str
        )
        .fetch_one(db())
        .await?;
        Ok(EventField::new(
            event_id,
            EventFieldValue::ImageCredit(image_credit),
        ))
    }

    async fn read_how_to_join(event_id: Ulid) -> Result<Self, Error> {
        use common::shared::db;
        let event_id_str = event_id.to_string();
        let how_to_join = sqlx::query_scalar!(
            "SELECT how_to_join FROM events WHERE event_id = ?",
            event_id_str
        )
        .fetch_one(db())
        .await?;
        Ok(EventField::new(
            event_id,
            EventFieldValue::HowToJoin(how_to_join),
        ))
    }

    async fn read_part_of(event_id: Ulid) -> Result<Self, Error> {
        use common::shared::db;
        let event_id_str = event_id.to_string();
        let part_of_str: Option<String> = sqlx::query_scalar!(
            "SELECT part_of FROM events WHERE event_id = ?",
            event_id_str
        )
        .fetch_one(db())
        .await?;
        let part_of = part_of_str.map(|s| s.parse::<Ulid>()).transpose()?;
        Ok(EventField::new(event_id, EventFieldValue::PartOf(part_of)))
    }

    // Add remaining read helpers compactly
    async fn read_location_type(event_id: Ulid) -> Result<Self, Error> {
        use common::shared::db;
        let event_id_str = event_id.to_string();
        let location_type = sqlx::query_scalar!(
            "SELECT location_type FROM events WHERE event_id = ?",
            event_id_str
        )
        .fetch_one(db())
        .await?;
        Ok(EventField::new(
            event_id,
            EventFieldValue::LocationType(location_type),
        ))
    }

    async fn read_entirely_online(event_id: Ulid) -> Result<Self, Error> {
        use common::shared::db;
        let event_id_str = event_id.to_string();
        let entirely_online = sqlx::query_scalar!(
            "SELECT entirely_online FROM events WHERE event_id = ?",
            event_id_str
        )
        .fetch_one(db())
        .await?;
        Ok(EventField::new(
            event_id,
            EventFieldValue::EntirelyOnline(entirely_online),
        ))
    }

    async fn read_also_online(event_id: Ulid) -> Result<Self, Error> {
        use common::shared::db;
        let event_id_str = event_id.to_string();
        let also_online = sqlx::query_scalar!(
            r#"SELECT also_online AS "also_online: bool" FROM events WHERE event_id = ?"#,
            event_id_str
        )
        .fetch_one(db())
        .await?;
        Ok(EventField::new(
            event_id,
            EventFieldValue::AlsoOnline(also_online),
        ))
    }

    async fn read_ticket_url(event_id: Ulid) -> Result<Self, Error> {
        use common::shared::db;
        let event_id_str = event_id.to_string();
        let ticket_url = sqlx::query_scalar!(
            "SELECT ticket_url FROM events WHERE event_id = ?",
            event_id_str
        )
        .fetch_one(db())
        .await?;
        Ok(EventField::new(
            event_id,
            EventFieldValue::TicketUrl(ticket_url),
        ))
    }

    async fn read_cost(event_id: Ulid) -> Result<Self, Error> {
        use common::shared::db;
        let event_id_str = event_id.to_string();
        let cost = sqlx::query_scalar!("SELECT cost FROM events WHERE event_id = ?", event_id_str)
            .fetch_one(db())
            .await?;
        Ok(EventField::new(event_id, EventFieldValue::Cost(cost)))
    }

    async fn read_specific_audience(event_id: Ulid) -> Result<Self, Error> {
        use common::shared::db;
        let event_id_str = event_id.to_string();
        let specific = sqlx::query_scalar!(
            r#"SELECT specific_audience AS "specific: bool" FROM events WHERE event_id = ?"#,
            event_id_str
        )
        .fetch_one(db())
        .await?;
        Ok(EventField::new(
            event_id,
            EventFieldValue::SpecificAudience(specific),
        ))
    }

    async fn read_limited_to(event_id: Ulid) -> Result<Self, Error> {
        use common::shared::db;
        let event_id_str = event_id.to_string();
        let limited_to = sqlx::query_scalar!(
            "SELECT limited_to FROM events WHERE event_id = ?",
            event_id_str
        )
        .fetch_one(db())
        .await?;
        Ok(EventField::new(
            event_id,
            EventFieldValue::LimitedTo(limited_to),
        ))
    }

    async fn read_location_name(event_id: Ulid) -> Result<Self, Error> {
        use common::shared::db;
        let event_id_str = event_id.to_string();
        let location_name = sqlx::query_scalar!(
            "SELECT location_name FROM events WHERE event_id = ?",
            event_id_str
        )
        .fetch_one(db())
        .await?;
        Ok(EventField::new(
            event_id,
            EventFieldValue::LocationName(location_name),
        ))
    }

    async fn read_location_description(event_id: Ulid) -> Result<Self, Error> {
        use common::shared::db;
        let event_id_str = event_id.to_string();
        let location_description = sqlx::query_scalar!(
            "SELECT location_description FROM events WHERE event_id = ?",
            event_id_str
        )
        .fetch_one(db())
        .await?;
        Ok(EventField::new(
            event_id,
            EventFieldValue::LocationDescription(location_description),
        ))
    }

    async fn read_address(event_id: Ulid) -> Result<Self, Error> {
        use common::shared::db;
        let event_id_str = event_id.to_string();
        let address = sqlx::query_scalar!(
            "SELECT address FROM events WHERE event_id = ?",
            event_id_str
        )
        .fetch_one(db())
        .await?;
        Ok(EventField::new(event_id, EventFieldValue::Address(address)))
    }

    async fn read_city(event_id: Ulid) -> Result<Self, Error> {
        use common::shared::db;
        let event_id_str = event_id.to_string();
        let city = sqlx::query_scalar!("SELECT city FROM events WHERE event_id = ?", event_id_str)
            .fetch_one(db())
            .await?;
        Ok(EventField::new(event_id, EventFieldValue::City(city)))
    }

    async fn read_zip(event_id: Ulid) -> Result<Self, Error> {
        use common::shared::db;
        let event_id_str = event_id.to_string();
        let zip = sqlx::query_scalar!("SELECT zip FROM events WHERE event_id = ?", event_id_str)
            .fetch_one(db())
            .await?;
        Ok(EventField::new(event_id, EventFieldValue::Zip(zip)))
    }

    async fn read_state(event_id: Ulid) -> Result<Self, Error> {
        use common::shared::db;
        let event_id_str = event_id.to_string();
        let state =
            sqlx::query_scalar!("SELECT state FROM events WHERE event_id = ?", event_id_str)
                .fetch_one(db())
                .await?;
        Ok(EventField::new(event_id, EventFieldValue::State(state)))
    }

    async fn read_country(event_id: Ulid) -> Result<Self, Error> {
        use common::shared::db;
        let event_id_str = event_id.to_string();
        let country = sqlx::query_scalar!(
            "SELECT country FROM events WHERE event_id = ?",
            event_id_str
        )
        .fetch_one(db())
        .await?;
        Ok(EventField::new(event_id, EventFieldValue::Country(country)))
    }

    async fn read_choices(
        event_id: Ulid,
        list: crate::choice::ChoiceList,
        field: fn(std::collections::BTreeSet<String>) -> EventFieldValue,
    ) -> Result<Self, Error> {
        let slugs = crate::choice::ChoiceValue::of_target(list, &event_id.to_string()).await?;
        Ok(EventField::new(event_id, field(slugs)))
    }

    async fn read_ticketing_begins(event_id: Ulid) -> Result<Self, Error> {
        use common::shared::db;
        let event_id_str = event_id.to_string();
        let ticketing_str: Option<String> = sqlx::query_scalar!(
            "SELECT ticketing_begins FROM events WHERE event_id = ?",
            event_id_str
        )
        .fetch_one(db())
        .await?;
        let ticketing_begins = ticketing_str.and_then(|s| TimeString::try_from(s).ok());
        Ok(EventField::new(
            event_id,
            EventFieldValue::TicketingBegins(ticketing_begins),
        ))
    }

    async fn read_outcomes_label(event_id: Ulid) -> Result<Self, Error> {
        use common::shared::db;
        let event_id_str = event_id.to_string();
        let outcomes_label = sqlx::query_scalar!(
            "SELECT outcomes_label FROM events WHERE event_id = ?",
            event_id_str
        )
        .fetch_one(db())
        .await?;
        Ok(EventField::new(
            event_id,
            EventFieldValue::OutcomesLabel(outcomes_label),
        ))
    }

    async fn read_outcomes_link(event_id: Ulid) -> Result<Self, Error> {
        use common::shared::db;
        let event_id_str = event_id.to_string();
        let outcomes_link = sqlx::query_scalar!(
            "SELECT outcomes_link FROM events WHERE event_id = ?",
            event_id_str
        )
        .fetch_one(db())
        .await?;
        Ok(EventField::new(
            event_id,
            EventFieldValue::OutcomesLink(outcomes_link),
        ))
    }

    async fn read_circuit_id(event_id: Ulid) -> Result<Self, Error> {
        use common::shared::db;
        let event_id_str = event_id.to_string();
        let circuit_id = sqlx::query_scalar!(
            "SELECT circuit_id FROM events WHERE event_id = ?",
            event_id_str
        )
        .fetch_one(db())
        .await?;
        Ok(EventField::new(
            event_id,
            EventFieldValue::CircuitId(circuit_id),
        ))
    }

    async fn read_point(event_id: Ulid) -> Result<Self, Error> {
        use common::shared::db;
        let event_id_str = event_id.to_string();
        let point: Option<String> = sqlx::query_scalar!(
            "SELECT AsGeoJSON(point) as 'point: String' FROM events WHERE event_id = ?",
            event_id_str
        )
        .fetch_one(db())
        .await?;
        Ok(EventField::new(event_id, EventFieldValue::Point(point)))
    }

    async fn read_regions(event_id: Ulid) -> Result<Self, Error> {
        use common::shared::db;
        let event_id_str = event_id.to_string();
        let regions: Option<String> = sqlx::query_scalar!(
            "SELECT AsGeoJSON(regions) as 'regions: String' FROM events WHERE event_id = ?",
            event_id_str
        )
        .fetch_one(db())
        .await?;
        Ok(EventField::new(event_id, EventFieldValue::Regions(regions)))
    }
}

impl LoadStorePeered for EventField {
    type DatabaseKey = (Ulid, EventFieldType);

    const GROUP: &str = "event";
    const SPECIFIC: &str = "field";

    #[tracing::instrument]
    async fn save_to_database(&self) -> Result<(), Error> {
        match &self.field {
            EventFieldValue::Status(status) => self.save_status(status).await,
            EventFieldValue::Created(created) => self.save_created(created).await,
            EventFieldValue::Flagged(flagged) => self.save_flagged(flagged).await,
            EventFieldValue::AdminNotes(notes) => self.save_admin_notes(notes).await,
            EventFieldValue::Welcomed(welcomed) => self.save_welcomed(welcomed).await,
            EventFieldValue::PageCreatorId(creator_id) => {
                self.save_page_creator_id(creator_id).await
            }
            EventFieldValue::Name(name) => self.save_name(name).await,
            EventFieldValue::Description(description) => self.save_description(description).await,
            EventFieldValue::Origin(origin) => self.save_origin(origin).await,
            EventFieldValue::Presenter(presenter) => self.save_presenter(presenter).await,
            EventFieldValue::Url(url) => self.save_url(url).await,
            EventFieldValue::Image(image) => self.save_image(image).await,
            EventFieldValue::ImageCredit(image_credit) => {
                self.save_image_credit(image_credit).await
            }
            EventFieldValue::TwitterName(twitter_name) => {
                self.save_twitter_name(twitter_name).await
            }
            EventFieldValue::FacebookPage(facebook_page) => {
                self.save_facebook_page(facebook_page).await
            }
            EventFieldValue::InstagramPage(instagram_page) => {
                self.save_instagram_page(instagram_page).await
            }
            EventFieldValue::LinkedinPage(linkedin_page) => {
                self.save_linkedin_page(linkedin_page).await
            }
            EventFieldValue::HowToJoin(how_to_join) => self.save_how_to_join(how_to_join).await,
            EventFieldValue::PartOf(part_of) => self.save_part_of(part_of).await,
            EventFieldValue::Projects(projects) => self.save_projects(projects).await,
            EventFieldValue::LocationType(location_type) => {
                self.save_location_type(location_type).await
            }
            EventFieldValue::EntirelyOnline(entirely_online) => {
                self.save_entirely_online(entirely_online).await
            }
            EventFieldValue::AlsoOnline(also_online) => self.save_also_online(also_online).await,
            EventFieldValue::LocationName(location_name) => {
                self.save_location_name(location_name).await
            }
            EventFieldValue::LocationDescription(location_description) => {
                self.save_location_description(location_description).await
            }
            EventFieldValue::Address(address) => self.save_address(address).await,
            EventFieldValue::City(city) => self.save_city(city).await,
            EventFieldValue::Zip(zip) => self.save_zip(zip).await,
            EventFieldValue::State(state) => self.save_state(state).await,
            EventFieldValue::Country(country) => self.save_country(country).await,
            EventFieldValue::Formats(slugs) => {
                self.save_choices(crate::choice::ChoiceList::EventFormat, slugs)
                    .await
            }
            EventFieldValue::Programs(slugs) => {
                self.save_choices(crate::choice::ChoiceList::EventProgram, slugs)
                    .await
            }
            EventFieldValue::Venues(slugs) => {
                self.save_choices(crate::choice::ChoiceList::EventVenue, slugs)
                    .await
            }
            EventFieldValue::Topics(slugs) => {
                self.save_choices(crate::choice::ChoiceList::Topic, slugs)
                    .await
            }
            EventFieldValue::Audience(slugs) => {
                self.save_choices(crate::choice::ChoiceList::Audience, slugs)
                    .await
            }
            EventFieldValue::AudienceGroups(slugs) => {
                self.save_choices(crate::choice::ChoiceList::AudienceGroup, slugs)
                    .await
            }
            EventFieldValue::SpecificAudience(specific) => {
                self.save_specific_audience(*specific).await
            }
            EventFieldValue::TicketingBegins(ticketing_begins) => {
                self.save_ticketing_begins(ticketing_begins).await
            }
            EventFieldValue::TicketUrl(ticket_url) => self.save_ticket_url(ticket_url).await,
            EventFieldValue::Cost(cost) => self.save_cost(cost).await,
            EventFieldValue::LimitedTo(limited_to) => self.save_limited_to(limited_to).await,
            EventFieldValue::Instances(instances) => self.save_instances(instances).await,
            EventFieldValue::Tags(tags) => self.save_tags(tags).await,
            EventFieldValue::Location(location) => location.save(self.event_id).await,
            EventFieldValue::Admission(admission) => admission.save(self.event_id).await,
            EventFieldValue::Registration(registration) => registration.save(self.event_id).await,
            EventFieldValue::OutcomesLabel(outcomes_label) => {
                self.save_outcomes_label(outcomes_label).await
            }
            EventFieldValue::OutcomesLink(outcomes_link) => {
                self.save_outcomes_link(outcomes_link).await
            }
            EventFieldValue::CircuitId(circuit_id) => self.save_circuit_id(circuit_id).await,
            EventFieldValue::Point(point) => self.save_point(point).await,
            EventFieldValue::Regions(regions) => self.save_regions(regions).await,
            EventFieldValue::Contacts(contacts) => self.save_contacts(contacts).await,
            EventFieldValue::PageEditorIds(ids) => self.save_page_editor_ids(ids).await,
            EventFieldValue::Reviewed(reviewed) => self.save_reviewed(reviewed).await,
            EventFieldValue::PublishedAt(published_at) => {
                self.save_published_at(published_at).await
            }
            EventFieldValue::FacebookEvent(facebook_event) => {
                self.save_facebook_event(facebook_event).await
            }
            EventFieldValue::EventId(_) => {
                // EventId is immutable and should not be updated
                Err(anyhow::anyhow!("EventId cannot be updated"))
            }
        }
    }

    #[tracing::instrument]
    async fn read_from_database(key: Self::DatabaseKey) -> Result<Self, Error> {
        let (event_id, field_type) = key;

        match field_type {
            EventFieldType::EventId => Ok(EventField::new(
                event_id,
                EventFieldValue::EventId(event_id),
            )),
            EventFieldType::Status => Self::read_status(event_id).await,
            EventFieldType::Created => Self::read_created(event_id).await,
            EventFieldType::Flagged => Self::read_flagged(event_id).await,
            EventFieldType::AdminNotes => Self::read_admin_notes(event_id).await,
            EventFieldType::Welcomed => Self::read_welcomed(event_id).await,
            EventFieldType::PageCreatorId => Self::read_page_creator_id(event_id).await,
            EventFieldType::Name => Self::read_name(event_id).await,
            EventFieldType::Description => Self::read_description(event_id).await,
            EventFieldType::Origin => Self::read_origin(event_id).await,
            EventFieldType::Presenter => Self::read_presenter(event_id).await,
            EventFieldType::Url => Self::read_url(event_id).await,
            EventFieldType::Image => Self::read_image(event_id).await,
            EventFieldType::ImageCredit => Self::read_image_credit(event_id).await,
            EventFieldType::TwitterName => Self::read_twitter_name(event_id).await,
            EventFieldType::FacebookPage => Self::read_facebook_page(event_id).await,
            EventFieldType::InstagramPage => Self::read_instagram_page(event_id).await,
            EventFieldType::LinkedinPage => Self::read_linkedin_page(event_id).await,
            EventFieldType::HowToJoin => Self::read_how_to_join(event_id).await,
            EventFieldType::PartOf => Self::read_part_of(event_id).await,
            EventFieldType::Projects => Ok(EventField::new(
                event_id,
                EventFieldValue::Projects(
                    crate::event::read_projects(common::shared::db(), &event_id.to_string())
                        .await?,
                ),
            )),
            EventFieldType::LocationType => Self::read_location_type(event_id).await,
            EventFieldType::EntirelyOnline => Self::read_entirely_online(event_id).await,
            EventFieldType::AlsoOnline => Self::read_also_online(event_id).await,
            EventFieldType::LocationName => Self::read_location_name(event_id).await,
            EventFieldType::LocationDescription => Self::read_location_description(event_id).await,
            EventFieldType::Address => Self::read_address(event_id).await,
            EventFieldType::City => Self::read_city(event_id).await,
            EventFieldType::Zip => Self::read_zip(event_id).await,
            EventFieldType::State => Self::read_state(event_id).await,
            EventFieldType::Country => Self::read_country(event_id).await,
            EventFieldType::Formats => {
                Self::read_choices(
                    event_id,
                    crate::choice::ChoiceList::EventFormat,
                    EventFieldValue::Formats,
                )
                .await
            }
            EventFieldType::Programs => {
                Self::read_choices(
                    event_id,
                    crate::choice::ChoiceList::EventProgram,
                    EventFieldValue::Programs,
                )
                .await
            }
            EventFieldType::Venues => {
                Self::read_choices(
                    event_id,
                    crate::choice::ChoiceList::EventVenue,
                    EventFieldValue::Venues,
                )
                .await
            }
            EventFieldType::Topics => {
                Self::read_choices(
                    event_id,
                    crate::choice::ChoiceList::Topic,
                    EventFieldValue::Topics,
                )
                .await
            }
            EventFieldType::Audience => {
                Self::read_choices(
                    event_id,
                    crate::choice::ChoiceList::Audience,
                    EventFieldValue::Audience,
                )
                .await
            }
            EventFieldType::AudienceGroups => {
                Self::read_choices(
                    event_id,
                    crate::choice::ChoiceList::AudienceGroup,
                    EventFieldValue::AudienceGroups,
                )
                .await
            }
            EventFieldType::SpecificAudience => Self::read_specific_audience(event_id).await,
            EventFieldType::TicketingBegins => Self::read_ticketing_begins(event_id).await,
            EventFieldType::TicketUrl => Self::read_ticket_url(event_id).await,
            EventFieldType::Cost => Self::read_cost(event_id).await,
            EventFieldType::LimitedTo => Self::read_limited_to(event_id).await,
            EventFieldType::Location => Ok(EventField::new(
                event_id,
                EventFieldValue::Location(
                    crate::event::location::EventLocation::read(event_id).await?,
                ),
            )),
            EventFieldType::Admission => Ok(EventField::new(
                event_id,
                EventFieldValue::Admission(
                    crate::event::admission::EventAdmission::read(event_id).await?,
                ),
            )),
            EventFieldType::Registration => Ok(EventField::new(
                event_id,
                EventFieldValue::Registration(
                    crate::event::registration::EventRegistration::read(event_id).await?,
                ),
            )),
            EventFieldType::Tags => Ok(EventField::new(
                event_id,
                EventFieldValue::Tags(
                    crate::event::read_tags(common::shared::db(), &event_id.to_string()).await?,
                ),
            )),
            EventFieldType::Instances => Ok(EventField::new(
                event_id,
                EventFieldValue::Instances(
                    crate::event::read_instances(common::shared::db(), &event_id.to_string())
                        .await?,
                ),
            )),
            EventFieldType::OutcomesLabel => Self::read_outcomes_label(event_id).await,
            EventFieldType::OutcomesLink => Self::read_outcomes_link(event_id).await,
            EventFieldType::CircuitId => Self::read_circuit_id(event_id).await,
            EventFieldType::Point => Self::read_point(event_id).await,
            EventFieldType::Regions => Self::read_regions(event_id).await,
            EventFieldType::Contacts => Self::read_contacts(event_id).await,
            EventFieldType::PageEditorIds => Self::read_page_editor_ids(event_id).await,
            EventFieldType::Reviewed => Self::read_reviewed(event_id).await,
            EventFieldType::PublishedAt => Self::read_published_at(event_id).await,
            EventFieldType::FacebookEvent => Self::read_facebook_event(event_id).await,
        }
    }
}
