//! An event as its page shows it, and as the forms of the page written for
//! machines (Markdown, schema.org) describe it: everything they say, loaded
//! once, as orrery's `EventDetail` (src/event/detail.rs) loads it for its
//! event page.

use anyhow::Error;
use common::shared::db;
use jiff::{Timestamp, tz::TimeZone};
use ulid::Ulid;

use super::{
    EventStatus,
    admission::{Admission, EventAdmission},
    description::{whole_description, whole_html, whole_markdown},
    registration::{EventRegistration, Registration},
    session::Session,
    zone::EventVenue,
};
use crate::{
    admin_area::StandsFor,
    audience::Who,
    choice::{ChoiceList, ChoiceValue},
    component::{
        detail_page::{
            PublishStatus,
            address::Address,
            events::{self, ListedEvent, Naming},
            linked::Related,
            parent::Parent,
        },
        line_icon::LineIcon,
    },
    project::location::LocationMode,
    rewrite::Described,
    search::link::FinderLink,
    share::Handles,
};

/// The address of the site the canonical addresses of pages are on.
const DOMAIN: &str = env!("DOMAIN");

/// The picture an event without one of its own is shown with, and shared
/// with: SciStarter's robot, as orrery shows one (`EventPreview::load_all`).
pub const NO_IMAGE: &str = "/-static/img/logo-robot.png";

/// The absolute address of the picture an event that saved `image` is shown
/// with: its own, else [`NO_IMAGE`].
pub fn shown_image(image: &str) -> String {
    match image.trim() {
        "" => format!(
            "{}{NO_IMAGE}",
            crate::component::detail_page::markdown::site()
        ),
        image => image.to_string(),
    }
}

/// The path of the page of the event `slug`.
pub fn path(slug: &str) -> String {
    format!("/events/{slug}")
}

/// The canonical address of the page of the event `slug`, which its share
/// tags, its canonical link and its Markdown name (Daniel, 2026-11-25).
pub fn page_url(slug: &str) -> String {
    format!("https://{DOMAIN}{}", path(slug))
}

/// Where an event is held, as its page writes it.
#[derive(Debug, Clone, PartialEq)]
pub enum Place {
    /// It gave no location type.
    Unstated,

    /// Online only.
    Virtual,

    /// Anywhere on the planet.
    Anywhere,

    /// Somewhere within an area: `label` names it, and `coverage` is its
    /// GeoJSON, for a map, when it has one to draw.
    Area {
        label: String,
        coverage: Option<String>,

        /// What the organizer gave of an address (a town, a state), which
        /// an area's page doesn't show; each part empty when not given.
        address: Address,

        /// The states or countries the area stands for: one, several for
        /// an area across borders, or none.
        stands_for: Vec<StandsFor>,
    },

    /// At an address.
    Venue {
        address: Address,

        /// Where it is on the map, when the event has been placed there.
        point: Option<Point>,

        /// Whether people can also join online.
        also_online: bool,
    },
}

/// How people attend an event, which its page and its finder card say
/// before anything else, in the handoff's words: in person, virtual, both
/// (hybrid), or wherever each person is. As orrery's `Attendance`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Attendance {
    InPerson,
    Virtual,
    Hybrid,
    Anywhere,
}

impl Attendance {
    /// How people attend an event held at `place`; nothing for a place
    /// unstated. One across an area is in person there.
    pub fn of(place: &Place) -> Option<Attendance> {
        match place {
            Place::Unstated => None,
            Place::Virtual => Some(Attendance::Virtual),
            Place::Anywhere => Some(Attendance::Anywhere),
            Place::Area { .. } => Some(Attendance::InPerson),
            Place::Venue {
                also_online: true, ..
            } => Some(Attendance::Hybrid),
            Place::Venue { .. } => Some(Attendance::InPerson),
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Attendance::InPerson => "In person",
            Attendance::Virtual => Place::VIRTUAL,
            Attendance::Hybrid => "Hybrid",
            Attendance::Anywhere => "Participate anywhere",
        }
    }

    pub fn icon(self) -> LineIcon {
        match self {
            Attendance::InPerson => LineIcon::Person,
            Attendance::Virtual => LineIcon::Screen,
            Attendance::Hybrid => LineIcon::Hybrid,
            Attendance::Anywhere => LineIcon::Globe,
        }
    }
}

/// A place on the map.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Point {
    pub latitude: f64,
    pub longitude: f64,
}

/// An event's location fields as stored, which its page and its finder
/// cards read the same way ([`Place::stored`]).
#[derive(Debug, Clone)]
pub struct StoredPlace<'a> {
    pub location_type: &'a str,
    pub entirely_online: bool,
    pub also_online: bool,
    pub name: &'a str,
    pub location_description: &'a str,
    pub street: &'a str,
    pub city: &'a str,
    pub state: &'a str,
    pub zip: &'a str,
    pub country: &'a str,
    pub latitude: Option<f64>,
    pub longitude: Option<f64>,

    /// Its regions as GeoJSON, when it has any.
    pub coverage: Option<String>,

    /// The states or countries its area stands for; a card gives no
    /// address, so it reads none.
    pub stands_for: Vec<StandsFor>,
}

impl Place {
    /// What an event held online is said to be.
    pub const VIRTUAL: &str = "Virtual";

    /// Where the event `stored` describes is held. Every part is trimmed.
    pub fn stored(stored: StoredPlace) -> Place {
        let trimmed = |text: &str| text.trim().to_string();
        let (city, state, country, street) = (
            trimmed(stored.city),
            trimmed(stored.state),
            trimmed(stored.country),
            trimmed(stored.street),
        );

        match LocationMode::of_event(stored.location_type, stored.entirely_online) {
            None => Place::Unstated,
            Some(LocationMode::Online) => Place::Virtual,
            Some(LocationMode::Anywhere) => Place::Anywhere,
            Some(LocationMode::Region) => Place::Area {
                label: area_label(
                    stored.location_description.trim(),
                    &city,
                    &state,
                    &country,
                    &street,
                ),
                coverage: stored.coverage,
                address: Address {
                    name: String::new(),
                    street,
                    city,
                    state,
                    zip: trimmed(stored.zip),
                    country,
                },
                stands_for: stored.stands_for,
            },
            Some(LocationMode::InPerson) => Place::Venue {
                address: Address {
                    name: trimmed(stored.name),
                    street,
                    city,
                    state,
                    zip: trimmed(stored.zip),
                    country,
                },
                point: match (stored.latitude, stored.longitude) {
                    // Null Island is where an event lands that was never
                    // placed.
                    (Some(latitude), Some(longitude)) if (latitude, longitude) != (0.0, 0.0) => {
                        Some(Point {
                            latitude,
                            longitude,
                        })
                    }
                    _ => None,
                },
                also_online: stored.also_online,
            },
        }
    }

    /// Where it's held, a line at a time, as a card writes it: a venue's
    /// name, street, locality and country, each it gave.
    pub fn lines(&self) -> Vec<String> {
        match self {
            Place::Unstated => Vec::new(),
            Place::Virtual => vec![Place::VIRTUAL.to_owned()],
            Place::Anywhere => vec!["Anywhere on the planet".to_owned()],
            Place::Area { label, .. } => vec![label.clone()],
            Place::Venue { address, .. } => address.lines(),
        }
    }

    /// Where it's held, on one line, as a listing of events says it.
    pub fn line(&self) -> String {
        self.lines().join(", ")
    }

    /// Its area as GeoJSON, when it's held across one with a map to draw.
    pub fn coverage(&self) -> Option<&str> {
        match self {
            Place::Area { coverage, .. } => coverage.as_deref(),
            _ => None,
        }
    }
}

/// An area's label, as orrery names one (`Where::new` for "NEAR"): its
/// location note, else the most specific part of an address it gave.
fn area_label(note: &str, city: &str, state: &str, country: &str, address: &str) -> String {
    if !note.is_empty() {
        return note.to_string();
    }
    if !city.is_empty() && !state.is_empty() {
        return format!("{city}, {state}");
    }
    [city, state, country, address]
        .into_iter()
        .find(|part| !part.is_empty())
        .unwrap_or("In an area or range")
        .to_string()
}

/// What the page offers as the way to go: register, when the event takes
/// registrations at a link, else learn more at its webpage.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Register,
    LearnMore,
}

impl Action {
    pub fn label(self) -> &'static str {
        match self {
            Action::Register => "Register",
            Action::LearnMore => "Learn more",
        }
    }
}

/// A project people take part in an event through, as the event's page
/// links it, by name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LinkedProject {
    pub name: String,

    /// The address of its page.
    pub path: String,
}

impl LinkedProject {
    /// The published projects the event `event_id` names in `projects`, in
    /// the order they were picked.
    pub async fn of_event(event_id: &str) -> Result<Vec<LinkedProject>, Error> {
        let rows = sqlx::query!(
            r#"SELECT p.name, e.slug AS "slug!"
               FROM event_projects ep
               JOIN projects p ON p.project_id = ep.project_id
               JOIN entities e ON e.kind = 'Project' AND e.target = p.project_id
               WHERE ep.event_id = ? AND e.publish = 1
               ORDER BY ep.position"#,
            event_id
        )
        .fetch_all(db())
        .await?;
        Ok(rows
            .into_iter()
            .map(|row| LinkedProject {
                name: row.name,
                path: crate::project::detail::path(&row.slug),
            })
            .collect())
    }
}

/// An event as its page shows it.
#[derive(Debug, Clone)]
pub struct EventDetail {
    pub event_id: Ulid,
    pub slug: String,
    pub name: String,

    /// The absolute address of its picture: its own, else [`NO_IMAGE`].
    pub image: String,
    pub image_credit: String,
    pub publish_status: PublishStatus,
    pub presenter: String,

    /// Its webpage.
    pub url: Option<String>,

    /// How people sign up: whether they must, and where.
    pub registration: EventRegistration,

    pub admission: EventAdmission,

    /// The whole description ([`super::description`]): as rich text is stored
    /// (Quill Delta, or what it was written in before), as HTML that's safe
    /// to show, and as Markdown for machines.
    pub description: String,
    pub description_html: String,
    pub description_markdown: String,

    /// Its formats, kinds of venue and programs, in list order; never
    /// Online, which its place says.
    pub formats: Vec<FinderLink>,
    pub venues: Vec<FinderLink>,
    pub programs: Vec<FinderLink>,
    pub topics: Vec<FinderLink>,

    /// Who it's for: open to everyone or which audiences, and its ages.
    pub who: Who,

    /// Every session, earliest first.
    pub sessions: Vec<Session>,

    /// The zone of its venue, whose clocks its times are told on; `None`
    /// tells them on the reader's.
    pub zone: Option<TimeZone>,

    pub place: Place,

    /// A note on where to meet, or what an area covers; empty for a virtual
    /// event, which isn't held anywhere. The page says it only where the
    /// place doesn't already ([`EventDetail::separate_location_note`]).
    pub location_note: String,

    /// The tags the viewer is shown, in the order they were given.
    pub tags: Vec<String>,

    /// The larger event it's part of, while that one is published.
    pub part_of: Option<Parent>,

    /// The published projects people take part in it through, in the order
    /// they were picked.
    pub projects: Vec<LinkedProject>,

    /// The published events part of it; its page relates those that aren't
    /// over.
    pub parts: Vec<ListedEvent>,

    /// The label and address of what came of it, which staff add after it.
    pub outcomes: Option<(String, String)>,

    /// Whether it's going ahead, was cancelled, or has expired.
    pub status: EventStatus,

    /// When it last changed, else when it was added.
    pub updated: Option<Timestamp>,

    /// Its social media accounts, as posts sharing it mention them.
    pub handles: Handles,
}

impl EventDetail {
    /// The projects and events related to it at `now`, which its page and
    /// its Markdown list.
    pub fn related(&self, now: Timestamp) -> Related {
        Related::of_event(&self.projects, self.part_of.as_ref(), &self.parts, now)
    }

    /// How people attend it, which its page says over its name.
    pub fn attendance(&self) -> Option<Attendance> {
        Attendance::of(&self.place)
    }

    /// The event `event_id`, whose page is at `slug` and is `published` or
    /// not, as it's shown to someone who is staff or not (`is_staff`).
    pub async fn load(
        event_id: Ulid,
        slug: &str,
        published: bool,
        is_staff: bool,
    ) -> Result<EventDetail, Error> {
        let id = event_id.to_string();
        let row = sqlx::query!(
            r#"
            SELECT
                name,
                status as "status: EventStatus",
                created,
                twitter_name,
                facebook_page,
                instagram_page,
                linkedin_page,
                published_at IS NOT NULL as "ever_published!: bool",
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
                specific_audience as "specific_audience: bool",
                part_of,
                outcomes_label,
                outcomes_link,
                (SELECT geojson FROM coverage_display WHERE target = events.event_id)
                    as "region_geojson: Option<String>",
                ST_Y(point) as "latitude: f64",
                ST_X(point) as "longitude: f64"
            FROM events
            WHERE event_id = ?
            "#,
            id
        )
        .fetch_optional(db())
        .await?
        .ok_or_else(|| anyhow::anyhow!("Event not found: {event_id}"))?;

        let (instances, tags, formats, venues, programs, topics, who, updated) = tokio::try_join!(
            super::read_instances(db(), &id),
            async {
                sqlx::query_scalar!(
                    "SELECT tag FROM event_tags WHERE event_id = ? ORDER BY rowid",
                    id
                )
                .fetch_all(db())
                .await
                .map_err(Error::from)
            },
            picks(ChoiceList::EventFormat, &id),
            picks(ChoiceList::EventVenue, &id),
            picks(ChoiceList::EventProgram, &id),
            picks(ChoiceList::Topic, &id),
            Who::read(
                Described::Event,
                &id,
                row.specific_audience,
                &row.limited_to
            ),
            crate::component::detail_page::last_updated(event_id, &row.created),
        )?;

        let in_area = LocationMode::of_event(&row.location_type, row.entirely_online)
            == Some(LocationMode::Region);
        let (part_of, projects, parts, stands_for) = tokio::try_join!(
            Parent::of_stored(row.part_of.as_deref()),
            LinkedProject::of_event(&id),
            events::naming(event_id, Naming::PartOf),
            async {
                if in_area {
                    StandsFor::of_event(&id).await
                } else {
                    Ok(Vec::new())
                }
            },
        )?;

        let zone = EventVenue {
            latitude: row.latitude,
            longitude: row.longitude,
            location_type: &row.location_type,
            entirely_online: row.entirely_online,
        }
        .zone();

        let trimmed = |text: &str| text.trim().to_string();
        let present = |text: &str| Some(text.trim().to_string()).filter(|text| !text.is_empty());
        let location_description = trimmed(&row.location_description);

        let place = Place::stored(StoredPlace {
            location_type: &row.location_type,
            entirely_online: row.entirely_online,
            also_online: row.also_online,
            name: &row.location_name,
            location_description: &row.location_description,
            street: &row.address,
            city: &row.city,
            state: &row.state,
            zip: &row.zip,
            country: &row.country,
            latitude: row.latitude,
            longitude: row.longitude,
            coverage: row.region_geojson.flatten(),
            stands_for,
        });

        let location_note = match &place {
            Place::Virtual => String::new(),
            _ => location_description,
        };

        let outcomes = match (
            row.outcomes_label.as_deref().map(str::trim),
            row.outcomes_link.as_deref().map(str::trim),
        ) {
            (Some(label), Some(link)) if !label.is_empty() && !link.is_empty() => {
                Some((label.to_string(), link.to_string()))
            }
            _ => None,
        };

        Ok(EventDetail {
            event_id,
            slug: slug.to_string(),
            publish_status: PublishStatus::of(published, row.ever_published),
            presenter: trimmed(&row.presenter),
            image: shown_image(&row.image),
            image_credit: trimmed(&row.image_credit),
            url: present(&row.url),
            registration: EventRegistration {
                registration: Registration::parse(&row.registration),
                ticket_url: trimmed(&row.ticket_url),
                ticketing_begins: row
                    .ticketing_begins
                    .and_then(|at| common::timestring::TimeString::try_from(at).ok()),
            },
            admission: EventAdmission {
                admission: Admission::parse(&row.admission),
                cost: row.cost,
            },
            description: whole_description(&row.description, &row.how_to_join),
            description_html: whole_html(&row.description, &row.how_to_join),
            description_markdown: whole_markdown(&row.description, &row.how_to_join),
            formats,
            venues,
            programs,
            topics,
            who,
            sessions: Session::all(&instances),
            zone,
            place,
            location_note,
            tags: tags
                .into_iter()
                .filter(|tag| crate::tag::shown_to(tag, is_staff))
                .collect(),
            part_of,
            projects,
            parts,
            outcomes,
            status: row.status,
            updated,
            handles: Handles::of(
                &row.twitter_name,
                &row.instagram_page,
                &row.facebook_page,
                &row.linkedin_page,
            ),
            name: row.name,
        })
    }

    /// The address of its page.
    pub fn path(&self) -> String {
        path(&self.slug)
    }

    /// The canonical address of its page.
    pub fn page_url(&self) -> String {
        page_url(&self.slug)
    }

    /// Where it takes registrations, if it gave a link for it.
    pub fn ticket_url(&self) -> Option<&str> {
        Some(self.registration.ticket_url.as_str()).filter(|url| !url.is_empty())
    }

    /// What the page offers as the way to go, if anything: register at the
    /// registration link, unless the event says none is needed or it's
    /// over, else learn more at its webpage.
    pub fn action(&self, now: Timestamp) -> Option<Action> {
        if self.ticket_url().is_some()
            && self.registration.registration != Some(Registration::NotNeeded)
            && !self.is_over(now)
        {
            Some(Action::Register)
        } else if self.url.is_some() {
            Some(Action::LearnMore)
        } else {
            None
        }
    }

    /// Where `action` leads.
    pub fn action_url(&self, action: Action) -> Option<&str> {
        match action {
            Action::Register => self.ticket_url(),
            Action::LearnMore => self.url.as_deref(),
        }
    }

    /// Its webpage, for the page to link beside `action`, unless that leads
    /// there.
    pub fn webpage_beside(&self, action: Option<Action>) -> Option<&str> {
        let led_to = action.and_then(|action| self.action_url(action));
        self.url.as_deref().filter(|url| led_to != Some(*url))
    }

    /// Whether every session has ended. An event that gave no dates hasn't.
    pub fn is_over(&self, now: Timestamp) -> bool {
        !self.sessions.is_empty() && self.sessions.iter().all(|session| session.is_over(now))
    }

    /// The sessions still to end, which a visitor can add to a calendar,
    /// with their places among all the sessions.
    pub fn upcoming_sessions(&self, now: Timestamp) -> impl Iterator<Item = (usize, &Session)> {
        self.sessions
            .iter()
            .enumerate()
            .filter(move |(_, session)| !session.is_over(now))
    }

    /// The sessions its page and its Markdown list at `now` (Daniel,
    /// 2026-11-30): those still to end; or, once every one has ended, the
    /// last, so that the page still says when the event was.
    pub fn listed_sessions(&self, now: Timestamp) -> Vec<&Session> {
        let upcoming: Vec<&Session> = self.upcoming_sessions(now).map(|(_, s)| s).collect();
        if upcoming.is_empty() {
            self.sessions.last().into_iter().collect()
        } else {
            upcoming
        }
    }

    /// The note on where it's held, as the page adds it below the place:
    /// empty when the place's own lines already say it, as an area that's
    /// described only by its note is labelled with it.
    pub fn separate_location_note(&self) -> &str {
        let note = self.location_note.trim();
        if self.place.lines().iter().any(|line| line.trim() == note) {
            ""
        } else {
            &self.location_note
        }
    }

    /// Where it's held, on one line, as a calendar names the place.
    pub fn location_line(&self) -> String {
        match &self.place {
            Place::Unstated | Place::Anywhere => String::new(),
            Place::Virtual => Place::VIRTUAL.into(),
            Place::Area { label, .. } => label.clone(),
            Place::Venue { address, .. } => address.lines().join(", "),
        }
    }

    /// What names session `session` in a calendar for good: the event and
    /// when the session begins, which stay put when other sessions come and
    /// go.
    pub fn session_uid(&self, session: &Session) -> String {
        format!(
            "event-{}-{}@scistarter.org",
            self.event_id,
            session.begin.as_second()
        )
    }
}

/// The values of `list` that the event `id` picks, in list order.
async fn picks(list: ChoiceList, id: &str) -> Result<Vec<FinderLink>, Error> {
    Ok(ChoiceValue::picked_by(list, id)
        .await?
        .iter()
        .map(FinderLink::to_events)
        .collect())
}

#[cfg(test)]
pub(crate) mod tests {
    use assert2::check;

    use super::*;
    use crate::event::session::tests::{at, session};

    /// How people attend follows from where an event is: one across an area
    /// is in person, one at a venue that's also online is hybrid.
    #[test]
    fn how_people_attend_follows_from_the_place() {
        let venue = |also_online| Place::Venue {
            address: Address::default(),
            point: None,
            also_online,
        };
        let area = Place::Area {
            label: "Long Island".into(),
            coverage: None,
            address: Address::default(),
            stands_for: Vec::new(),
        };
        let attending = |place: &Place| Attendance::of(place).map(Attendance::label);
        check!(attending(&Place::Unstated) == None);
        check!(attending(&Place::Virtual) == Some("Virtual"));
        check!(attending(&Place::Anywhere) == Some("Participate anywhere"));
        check!(attending(&area) == Some("In person"));
        check!(attending(&venue(false)) == Some("In person"));
        check!(attending(&venue(true)) == Some("Hybrid"));
        check!(Attendance::Hybrid.icon() == LineIcon::Hybrid);
    }

    /// A published beach hike on the 25th of November 2026, which says
    /// nothing else.
    pub(crate) fn hike() -> EventDetail {
        EventDetail {
            event_id: Ulid::nil(),
            slug: "beach-hike".into(),
            name: "Beach Hike".into(),
            image: String::new(),
            image_credit: String::new(),
            publish_status: PublishStatus::Published,
            presenter: String::new(),
            url: None,
            registration: EventRegistration::default(),
            admission: EventAdmission::default(),
            description: String::new(),
            description_html: String::new(),
            description_markdown: String::new(),
            formats: Vec::new(),
            venues: Vec::new(),
            programs: Vec::new(),
            topics: Vec::new(),
            who: Who::default(),
            sessions: vec![session("2026-11-25T16:30:00Z", "2026-11-25T17:30:00Z")],
            zone: None,
            place: Place::Unstated,
            location_note: String::new(),
            tags: Vec::new(),
            part_of: None,
            projects: Vec::new(),
            parts: Vec::new(),
            outcomes: None,
            status: EventStatus::Active,
            updated: None,
            handles: Handles::default(),
        }
    }

    const BEFORE: &str = "2026-11-24T12:00:00Z";
    const AFTER: &str = "2026-11-26T12:00:00Z";

    #[test]
    fn the_way_to_go_is_registering_when_there_is_a_link_to_register_at() {
        let mut event = hike();
        event.url = Some("https://parks.ny.gov/hike".into());
        event.registration.ticket_url = "https://tickets.example/hike".into();
        event.registration.registration = Some(Registration::Required);

        check!(event.action(at(BEFORE)) == Some(Action::Register));
        check!(event.action_url(Action::Register) == Some("https://tickets.example/hike"));

        event.registration.registration = None;
        check!(event.action(at(BEFORE)) == Some(Action::Register));
    }

    #[test]
    fn the_way_to_go_is_learning_more_when_registration_isnt_needed_or_is_past() {
        let mut event = hike();
        event.url = Some("https://parks.ny.gov/hike".into());
        event.registration.ticket_url = "https://tickets.example/hike".into();

        event.registration.registration = Some(Registration::NotNeeded);
        check!(event.action(at(BEFORE)) == Some(Action::LearnMore));

        event.registration.registration = Some(Registration::Required);
        check!(event.action(at(AFTER)) == Some(Action::LearnMore));

        event.url = None;
        check!(event.action(at(AFTER)) == None);
    }

    #[test]
    fn the_webpage_is_linked_unless_the_button_leads_there() {
        let mut event = hike();
        check!(event.webpage_beside(None) == None);

        event.url = Some("https://parks.ny.gov/hike".into());
        check!(event.webpage_beside(event.action(at(BEFORE))) == None);

        event.registration.ticket_url = "https://tickets.example/hike".into();
        check!(event.webpage_beside(event.action(at(BEFORE))) == Some("https://parks.ny.gov/hike"));

        event.registration.ticket_url = "https://parks.ny.gov/hike".into();
        check!(event.webpage_beside(event.action(at(BEFORE))) == None);
    }

    #[test]
    fn a_venue_is_written_on_one_line_for_calendars() {
        let mut event = hike();
        event.place = Place::Venue {
            address: Address {
                name: "Wildwood State Park".into(),
                street: "1368 Sound Avenue".into(),
                city: "Calverton".into(),
                state: "New York".into(),
                zip: "11933".into(),
                country: "United States".into(),
            },
            point: None,
            also_online: false,
        };

        check!(
            event.location_line()
                == "Wildwood State Park, 1368 Sound Avenue, Calverton, New York 11933, United States"
        );

        event.place = Place::Virtual;
        check!(event.location_line() == "Virtual");
    }

    #[test]
    fn an_area_is_named_by_its_note_else_by_its_address() {
        check!(
            area_label("Long Island beaches", "Calverton", "NY", "", "") == "Long Island beaches"
        );
        check!(area_label("", "Calverton", "NY", "US", "") == "Calverton, NY");
        check!(area_label("", "", "", "US", "") == "US");
        check!(area_label("", "", "", "", "") == "In an area or range");
    }

    #[test]
    fn only_sessions_still_to_end_go_to_a_calendar() {
        let mut event = hike();
        event
            .sessions
            .push(session("2026-12-02T16:30:00Z", "2026-12-02T17:30:00Z"));

        let upcoming: Vec<usize> = event.upcoming_sessions(at(AFTER)).map(|(i, _)| i).collect();
        check!(upcoming == vec![1]);
        check!(!event.is_over(at(AFTER)));
        check!(event.is_over(at("2026-12-03T00:00:00Z")));
    }

    #[test]
    fn ended_sessions_are_listed_only_once_every_one_has() {
        let mut event = hike();
        event
            .sessions
            .push(session("2026-12-02T16:30:00Z", "2026-12-02T17:30:00Z"));

        let listed = |now| -> Vec<Timestamp> {
            event
                .listed_sessions(at(now))
                .iter()
                .map(|s| s.begin)
                .collect()
        };
        check!(listed(BEFORE).len() == 2);
        check!(listed(AFTER) == vec![at("2026-12-02T16:30:00Z")]);
        check!(listed("2026-12-03T00:00:00Z") == vec![at("2026-12-02T16:30:00Z")]);
    }

    #[test]
    fn an_event_without_a_picture_is_shown_with_the_robot() {
        let robot = format!(
            "{}/-static/img/logo-robot.png",
            crate::component::detail_page::markdown::site()
        );
        check!(shown_image("") == robot);
        check!(shown_image("  ") == robot);
        check!(
            shown_image(" https://media.scistarter.org/hike.jpg ")
                == "https://media.scistarter.org/hike.jpg"
        );
    }

    #[test]
    fn a_location_note_the_place_already_says_is_not_said_again() {
        let mut event = hike();
        event.place = Place::Area {
            label: "Along the Sound shoreline".into(),
            coverage: None,
            address: Address::default(),
            stands_for: Vec::new(),
        };
        event.location_note = "Along the Sound shoreline".into();
        check!(event.separate_location_note() == "");

        event.place = Place::Area {
            label: "Suffolk County".into(),
            coverage: None,
            address: Address::default(),
            stands_for: Vec::new(),
        };
        check!(event.separate_location_note() == "Along the Sound shoreline");

        event.place = Place::Venue {
            address: Address {
                name: "Wildwood State Park".into(),
                ..Address::default()
            },
            point: None,
            also_online: false,
        };
        event.location_note = "Meet at the beach parking lot".into();
        check!(event.separate_location_note() == "Meet at the beach parking lot");

        event.location_note = "Wildwood State Park".into();
        check!(event.separate_location_note() == "");
    }
}
