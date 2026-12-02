//! The event form's fields: as a submission sends them ([`EventForm`]), and
//! as the form shows them ([`FormValues`]): blank for a new event, filled in
//! from the saved event for an edit, or as submitted when a submission comes
//! back.

use jiff::{Timestamp, tz::TimeZone};
use serde::Deserialize;

use super::build::Saved;
use crate::{
    choice::ChoiceList,
    component::date_row::DateRowValues,
    event::{
        EventInstance,
        admission::Admission,
        attendance::Attendance,
        registration::Registration,
        repeat::{RepeatFrequency, Repetition},
    },
    project::location::LocationMode,
};

/// The form as a submission sends it.
#[derive(Debug, Deserialize)]
pub struct EventForm {
    /// The `?exchange=` a new event's form was opened with, carried in a
    /// hidden field.
    #[serde(default)]
    pub exchange: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default, deserialize_with = "crate::form::empty_as_none")]
    pub location_mode: Option<LocationMode>,
    #[serde(default)]
    pub location_name: String,
    #[serde(default)]
    pub location_description: String,
    #[serde(default)]
    pub address: String,
    #[serde(default)]
    pub city: String,
    #[serde(default)]
    pub state: String,
    #[serde(default)]
    pub zip: String,
    #[serde(default)]
    pub country: String,
    /// Coordinates of the place chosen in the location picker's type-ahead
    /// search, when one was picked, or where a saved event is pinned (empty
    /// for a hand-entered address).
    #[serde(default)]
    pub latitude: String,
    #[serde(default)]
    pub longitude: String,
    /// GeoJSON populated by the reusable map-draw component.
    #[serde(default)]
    pub regions: String,
    /// The event's webpage.
    #[serde(default)]
    pub url: String,
    /// What was left typed in the location picker's place search; read only
    /// to say, when no address was given, that it went unused.
    #[serde(default)]
    pub place_query: String,
    /// The slugs of the formats, programs or campaigns and kinds of venue
    /// ticked.
    #[serde(default)]
    pub formats: Vec<String>,
    #[serde(default)]
    pub programs: Vec<String>,
    /// The kind of venue chosen, empty for none.
    #[serde(default)]
    pub venue: String,
    /// The slugs of the topics ticked.
    #[serde(default)]
    pub topics: Vec<String>,
    /// The slugs of the audiences ticked.
    #[serde(default)]
    pub audience: Vec<String>,
    #[serde(default)]
    pub presenter: String,
    #[serde(default)]
    pub image: String,
    #[serde(default)]
    pub image_credit: String,
    /// Absent when the form didn't ask it, which keeps what was saved.
    #[serde(default)]
    pub how_to_join: Option<String>,
    #[serde(default)]
    pub tags: String,
    /// When registration opens, unless nobody registers.
    #[serde(default)]
    pub ticketing_date: String,
    #[serde(default)]
    pub ticketing_time: String,
    #[serde(default)]
    pub ticketing_timezone: String,
    /// Where people register or get tickets, taken only when they must or
    /// may register.
    #[serde(default)]
    pub ticket_url: String,
    /// The answer to "Registration required?".
    #[serde(default, deserialize_with = "crate::form::empty_as_none")]
    pub registration: Option<Registration>,
    /// The answer to "Admission".
    #[serde(default, deserialize_with = "crate::form::empty_as_none")]
    pub admission: Option<Admission>,
    /// The price, or the suggested donation.
    #[serde(default)]
    pub cost: String,
    #[serde(default)]
    pub instances: Vec<InstanceInput>,
    #[serde(default)]
    pub attendance: Attendance,
    /// The audience the event is meant for, read only when it is for a
    /// specific one.
    #[serde(default)]
    pub limited_to: String,
    /// The publish switch, sent while it's on. Only a published event's form
    /// offers it, to take the event out of the listings.
    #[serde(default)]
    pub publish: Option<String>,
}

/// One date/time row as a submission sends it.
#[derive(Debug, Deserialize)]
pub struct InstanceInput {
    #[serde(default)]
    pub begin_date: String,
    #[serde(default)]
    pub begin_time: String,
    #[serde(default)]
    pub timezone: String,
    /// Checkbox: present when the visitor added an end date/time.
    #[serde(default)]
    pub has_end: Option<String>,
    #[serde(default)]
    pub end_date: String,
    #[serde(default)]
    pub end_time: String,
    /// How the date/time repeats, and through when.
    #[serde(default)]
    pub repeat_frequency: RepeatFrequency,
    #[serde(default)]
    pub repeat_until: String,
    /// Which of the saved event's dates the row was opened showing (its
    /// place among them, earliest first); none for a row added since. The
    /// date itself is looked up by it, never read back from the form.
    #[serde(default)]
    pub stored: Option<usize>,
}

impl InstanceInput {
    pub fn repetition(&self) -> Repetition {
        Repetition {
            frequency: self.repeat_frequency,
            until: self.repeat_until.clone(),
        }
    }

    /// The row's values, as the form shows them again.
    fn values(&self) -> DateRowValues {
        DateRowValues {
            begin_date: self.begin_date.clone(),
            begin_time: self.begin_time.clone(),
            timezone: self.timezone.clone(),
            has_end: self.has_end.is_some(),
            end_date: self.end_date.clone(),
            end_time: self.end_time.clone(),
        }
    }
}

/// The form's fields as it shows them.
#[derive(Debug, Default)]
pub struct FormValues {
    pub exchange: String,
    pub name: String,
    pub description: String,
    pub location_mode: String,
    pub location_name: String,
    pub location_description: String,
    pub address: String,
    pub city: String,
    pub state: String,
    pub zip: String,
    pub country: String,
    pub latitude: String,
    pub longitude: String,
    pub regions: String,
    pub url: String,
    pub place_query: String,
    pub formats: Vec<String>,
    pub programs: Vec<String>,
    pub venue: String,
    pub topics: Vec<String>,
    pub audience: Vec<String>,
    pub presenter: String,
    pub image: String,
    pub image_credit: String,
    pub how_to_join: String,
    pub tags: String,
    pub ticketing_date: String,
    pub ticketing_time: String,
    pub ticketing_timezone: String,
    pub ticket_url: String,
    pub registration: Option<Registration>,
    pub admission: Option<Admission>,
    pub cost: String,
    pub instances: Vec<InstanceValues>,
    /// Whether the event is meant for a specific audience, and which.
    pub attendance: Attendance,
    pub limited_to: String,
    /// Whether the publish switch is on, for a published event's form.
    pub publish: bool,
}

/// One of the form's date/time rows, as submitted or as shown: the date,
/// how it repeats, and which saved date it shows.
#[derive(Debug, Clone, Default)]
pub struct InstanceValues {
    pub row: DateRowValues,
    pub repetition: Repetition,
    pub stored: Option<StoredRow>,
}

/// The saved date a row was opened showing.
#[derive(Debug, Clone)]
pub struct StoredRow {
    /// Its place among the saved event's dates, earliest first.
    pub index: usize,
    pub instance: EventInstance,
    /// Whether the row is shown on UTC's clocks only because the event has
    /// no zone of its own: the page's script moves it to the viewer's.
    pub follow_viewer: bool,
}

impl FormValues {
    /// A new event's form: one date, not repeating, added through the
    /// exchange `exchange` names (empty for none).
    pub fn blank(exchange: String) -> Self {
        FormValues {
            exchange,
            instances: vec![InstanceValues::default()],
            ..Default::default()
        }
    }

    /// The form as `form` submitted it, the rows naming saved dates naming
    /// `saved`'s.
    pub fn submitted(form: &EventForm, saved: Option<&Saved>) -> Self {
        let mut instances: Vec<InstanceValues> = form
            .instances
            .iter()
            .map(|input| InstanceValues {
                row: input.values(),
                repetition: input.repetition(),
                stored: input.stored.and_then(|index| {
                    Some(StoredRow {
                        index,
                        instance: saved?.instance(index)?.clone(),
                        follow_viewer: false,
                    })
                }),
            })
            .collect();
        if instances.is_empty() {
            instances.push(InstanceValues::default());
        }

        FormValues {
            exchange: form.exchange.clone(),
            name: form.name.clone(),
            description: form.description.clone(),
            location_mode: form
                .location_mode
                .map(|mode| mode.as_str().to_string())
                .unwrap_or_default(),
            location_name: form.location_name.clone(),
            location_description: form.location_description.clone(),
            address: form.address.clone(),
            city: form.city.clone(),
            state: form.state.clone(),
            zip: form.zip.clone(),
            country: form.country.clone(),
            latitude: form.latitude.clone(),
            longitude: form.longitude.clone(),
            regions: form.regions.clone(),
            url: form.url.clone(),
            place_query: form.place_query.clone(),
            formats: form.formats.clone(),
            programs: form.programs.clone(),
            venue: form.venue.clone(),
            topics: form.topics.clone(),
            audience: form.audience.clone(),
            presenter: form.presenter.clone(),
            image: form.image.clone(),
            image_credit: form.image_credit.clone(),
            how_to_join: form.how_to_join.clone().unwrap_or_default(),
            tags: form.tags.clone(),
            ticketing_date: form.ticketing_date.clone(),
            ticketing_time: form.ticketing_time.clone(),
            ticketing_timezone: form.ticketing_timezone.clone(),
            ticket_url: form.ticket_url.clone(),
            registration: form.registration,
            admission: form.admission,
            cost: form.cost.clone(),
            instances,
            attendance: form.attendance,
            limited_to: form.limited_to.clone(),
            publish: form.publish.is_some(),
        }
    }

    /// The form filled in from the event as `saved`, as someone, staff or
    /// not (`is_staff`), is shown it: staff's own tags only to staff.
    pub async fn of_saved(saved: &Saved, is_staff: bool) -> Result<Self, anyhow::Error> {
        let event = &saved.event;
        let follow_viewer = saved.zone.is_none();
        let zone = saved.zone.clone().unwrap_or(TimeZone::UTC);

        let mut instances: Vec<InstanceValues> = event
            .instances
            .iter()
            .enumerate()
            .map(|(index, instance)| InstanceValues {
                row: DateRowValues::of_instance(instance, &zone),
                repetition: Repetition::default(),
                stored: Some(StoredRow {
                    index,
                    instance: instance.clone(),
                    follow_viewer,
                }),
            })
            .collect();
        if instances.is_empty() {
            instances.push(InstanceValues::default());
        }

        let (ticketing_date, ticketing_time, ticketing_timezone) = event
            .ticketing_begins
            .as_deref()
            .and_then(|opens| opens.parse::<Timestamp>().ok())
            .map(|opens| {
                let opens = opens.to_zoned(zone.clone());
                (
                    opens.strftime("%Y-%m-%d").to_string(),
                    opens.strftime("%H:%M").to_string(),
                    zone.iana_name().unwrap_or("UTC").to_string(),
                )
            })
            .unwrap_or_default();

        let (latitude, longitude) = saved
            .address
            .coordinates
            .map(|(latitude, longitude)| (latitude.to_string(), longitude.to_string()))
            .unwrap_or_default();

        let slugs = |list: ChoiceList| -> Vec<String> {
            event.picks(list).into_iter().flatten().cloned().collect()
        };

        Ok(FormValues {
            exchange: String::new(),
            name: event.name.clone(),
            description: crate::rich_text::editable(&event.description),
            location_mode: LocationMode::of_event(&event.location_type, event.entirely_online)
                .map(LocationMode::as_str)
                .unwrap_or_default()
                .to_string(),
            location_name: event.location_name.clone(),
            location_description: event.location_description.clone(),
            address: event.address.clone(),
            city: event.city.clone(),
            state: event.state.clone(),
            zip: event.zip.clone(),
            country: event.country.clone(),
            latitude,
            longitude,
            regions: event.regions.clone().unwrap_or_default(),
            url: event.url.clone(),
            place_query: String::new(),
            formats: slugs(ChoiceList::EventFormat),
            programs: slugs(ChoiceList::EventProgram),
            venue: crate::event::first_offered(ChoiceList::EventVenue, &event.venues)
                .await?
                .unwrap_or_default(),
            topics: slugs(ChoiceList::Topic),
            audience: slugs(ChoiceList::Audience),
            presenter: event.presenter.clone(),
            image: event.image.clone(),
            image_credit: event.image_credit.clone(),
            how_to_join: crate::rich_text::editable(&event.how_to_join),
            tags: crate::tag::shown_list(event.tags.iter().map(|tag| tag.as_str()), is_staff),
            ticketing_date,
            ticketing_time,
            ticketing_timezone,
            ticket_url: event.ticket_url.clone(),
            registration: event.registration,
            admission: event.admission,
            cost: event.cost.clone(),
            instances,
            attendance: Attendance::of(&event.limited_to),
            limited_to: event.limited_to.clone(),
            publish: saved.published,
        })
    }
}
