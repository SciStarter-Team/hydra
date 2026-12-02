//! Checking a submission of the event form, and building the event it saves.
//!
//! The form is judged against its [`Original`]: nothing, for a new event, or
//! the event as it is saved, reloaded for every submission and every check,
//! for an edit. A saved value left as it was is kept just so, even when a new
//! event would be refused it, as orrery's event form keeps it: a date that
//! has passed, a missing cover image, an event without topics, a price never
//! given, the ages of an event for everyone, deprecated event types, staff's
//! own tags, and when registration opens.

use std::collections::{BTreeMap, BTreeSet};

use common::{
    message::user::{UserEmailInfo, UserEmailInfoRequest},
    service::request,
    timestring::TimeString,
};
use jiff::{Timestamp, Zoned, tz::TimeZone};
use ulid::Ulid;

use super::values::EventForm;
use crate::{
    choice::{ChoiceList, ChoiceValue, NOTHING_KEPT, OrreryValue},
    component::floating_field::{FormError, FormErrors},
    contact::{Contact, ContactRole},
    event::{
        EventInstance,
        admission::{Admission, EventAdmission},
        all::EventAll,
        attendance::{Attendance, EventAttendance},
        location::{EventLocation, LocationInput, SavedAddress, answered_venue, settle_online},
        rules::{self, DateRow, Refusal, RowReading},
    },
    peering::LoadStorePeered,
    project::location::{LocationMode, PlaceGiven},
};

/// What a submission of the form is judged against.
#[derive(Debug)]
pub enum Original {
    /// A new event, which nothing was saved for.
    New,
    Saved(Box<Saved>),
}

/// An event as it is saved, which its form edits.
#[derive(Debug, Clone)]
pub struct Saved {
    /// The event, its dates earliest first, which is how the form's rows
    /// name them.
    pub event: EventAll,
    pub slug: String,
    /// Whether its page is published.
    pub published: bool,
    /// The zone of its venue, whose clocks its dates are shown on.
    pub zone: Option<TimeZone>,
    /// The address it's saved at, and where it's pinned.
    pub address: SavedAddress,
}

impl Saved {
    /// The event `event_id`, whose page is at `slug`, as it is saved.
    pub async fn load(
        event_id: Ulid,
        slug: String,
        published: bool,
    ) -> Result<Self, anyhow::Error> {
        let mut event = EventAll::load(event_id).await?;
        event
            .instances
            .sort_by(|a, b| (&*a.begin, &*a.end).cmp(&(&*b.begin, &*b.end)));
        let id = event_id.to_string();
        Ok(Saved {
            zone: crate::event::zone::of_event(&id).await?,
            address: SavedAddress::of_event(&id).await?,
            event,
            slug,
            published,
        })
    }

    /// The saved date at `index`, earliest first.
    pub fn instance(&self, index: usize) -> Option<&EventInstance> {
        self.event.instances.get(index)
    }
}

impl Original {
    pub fn saved(&self) -> Option<&Saved> {
        match self {
            Original::New => None,
            Original::Saved(saved) => Some(saved),
        }
    }

    /// What the event is saved picking from `list`, which an edit may keep
    /// though the list has since deprecated it; nothing for a new event.
    pub fn kept(&self, list: ChoiceList) -> &BTreeSet<String> {
        self.saved()
            .and_then(|saved| saved.event.picks(list))
            .unwrap_or(NOTHING_KEPT)
    }

    /// The answer to "Admission" it was saved with, which goes on being
    /// offered.
    pub fn kept_admission(&self) -> Option<Admission> {
        self.saved().and_then(|saved| saved.event.admission)
    }

    /// Whether the form asks how to participate: only of an event saved with
    /// instructions.
    pub fn asks_how_to_join(&self) -> bool {
        self.saved()
            .is_some_and(|saved| !saved.event.how_to_join.trim().is_empty())
    }

    /// A saved value of the event, `value` of it, or `None` for a new event:
    /// what each check that's made only of a changed value is given.
    fn stored<'a, T: ?Sized>(&'a self, value: impl FnOnce(&'a EventAll) -> &'a T) -> Option<&'a T> {
        self.saved().map(|saved| value(&saved.event))
    }
}

/// Check the form `form` submitted against `original`, and build the event it
/// saves, without what's asked of it from its lists ([`pick_choices`]), and,
/// for a new event, without who made it, its contact, or its exchange; or
/// say everything there is to fix. Someone who is staff (`is_staff`) sets
/// staff's own tags; anyone else keeps those saved.
///
/// Every check the form makes is here (the form is `novalidate`), in the
/// order orrery's event form makes the same checks in its `check`: the name;
/// the dates and where it's held; the cover image and description; who it's
/// for; how people join it; the links; admission; its topics; and when
/// registration opens. As orrery's does, it finds every problem rather than
/// stopping at the first, and passes over the checks that a value refused
/// would leave meaningless: where an event is held, with no answer to how
/// it's held; a date's repetition, with the date refused.
pub fn build(
    form: &EventForm,
    original: &Original,
    is_staff: bool,
) -> Result<EventAll, FormErrors> {
    let mut errors = FormErrors::new();

    errors.take(rules::name(&form.name).map_err(refused));
    let name = form.name.trim();

    // Read the date/time rows, each with the row it's in, noting whether any
    // was filled in at all, passing or not. A saved date left as it was is
    // kept as saved, looked up by the row, never read back from the form.
    let now = Zoned::now();
    let mut instances = Vec::new();
    let mut dated = false;
    for (row, input) in form.instances.iter().enumerate() {
        let stored = input
            .stored
            .and_then(|index| original.saved()?.instance(index));
        let reading = rules::date_row(
            DateRow {
                begin_date: &input.begin_date,
                begin_time: &input.begin_time,
                end: input
                    .has_end
                    .is_some()
                    .then_some((input.end_date.as_str(), input.end_time.as_str())),
                timezone: &input.timezone,
            },
            stored,
            &now,
        );
        let repeated = |base| {
            input
                .repetition()
                .occurrences(base)
                .map_err(|refusal| refused_in_row(refusal, row))
        };
        match reading {
            Ok(RowReading::Blank) => {} // an untouched row
            Ok(RowReading::Dated(base)) => {
                dated = true;
                instances.extend(errors.take(repeated(&base)).into_iter().flatten());
            }
            Ok(RowReading::Kept(base)) => {
                dated = true;
                let stored = stored.expect("a kept row is a saved date").clone();
                match base.filter(|_| input.repetition().repeats()) {
                    // Repeated from the date as saved, which comes first.
                    Some(base) => {
                        if let Some(mut repeats) = errors.take(repeated(&base)) {
                            if let Some(first) = repeats.first_mut() {
                                *first = stored;
                            }
                            instances.extend(repeats);
                        }
                    }
                    None => instances.push(stored),
                }
            }
            Err(refusal) => {
                dated = true;
                errors.push(refused_in_row(refusal, row));
            }
        }
    }
    errors.take(rules::some_date(dated).map_err(|refusal| refused_in_row(refusal, 0)));

    let mode = errors.take(rules::mode(form.location_mode).map_err(refused));
    if let Some(mode) = mode {
        errors.take(
            rules::place(
                mode,
                PlaceGiven {
                    location_name: &form.location_name,
                    address: &form.address,
                    city: &form.city,
                    place_query: &form.place_query,
                },
            )
            .map_err(refused),
        );
        errors.take(rules::area(mode, &form.regions, &form.location_description).map_err(refused));
    }

    // Event details, the section after "When and where".
    errors.take(
        rules::image(&form.image, original.stored(|event| event.image.as_str())).map_err(refused),
    );
    errors.take(rules::description(&form.description).map_err(refused));

    // Who can participate, the section after "Event details". The ages
    // ticked are read against their list, and an event ticking none given
    // its ages, once it's built.
    let stored_attendance = original.saved().map(|saved| EventAttendance {
        limited_to: saved.event.limited_to.clone(),
        ages: saved.event.audience.clone(),
    });
    let attendance = errors.take(
        rules::attendance(
            form.attendance,
            &form.limited_to,
            form.audience.iter().cloned().collect(),
            stored_attendance.as_ref(),
        )
        .map_err(refused),
    );

    let how_to_join = form
        .how_to_join
        .as_deref()
        .or(original.stored(|event| event.how_to_join.as_str()))
        .unwrap_or_default();
    let stored_ticket_url = original.stored(|event| event.ticket_url.as_str());
    let ticket_url =
        rules::settled_ticket_link(&form.ticket_url, form.registration, stored_ticket_url);
    if let Some(mode) = mode {
        errors.take(
            rules::way_to_join(mode, how_to_join, &form.url, ticket_url, form.registration)
                .map_err(refused),
        );
    }

    errors
        .take(rules::link(&form.url, original.stored(|event| event.url.as_str())).map_err(refused));
    errors.take(
        rules::ticket_link(ticket_url, form.registration, stored_ticket_url).map_err(refused),
    );

    let stored_admission = original.saved().map(|saved| EventAdmission {
        admission: saved.event.admission,
        cost: saved.event.cost.clone(),
    });
    let admission = errors.take(
        rules::admission(form.admission, &form.cost, stored_admission.as_ref()).map_err(refused),
    );

    errors.take(
        rules::topics(
            crate::choice::distinct_picks(&form.topics),
            original.saved().map(|saved| saved.event.topics.len()),
        )
        .map_err(refused),
    );

    let ticketing_begins = errors.take(
        rules::registration_opens(
            form.registration,
            &form.ticketing_date,
            &form.ticketing_time,
            &form.ticketing_timezone,
        )
        .map_err(refused),
    );

    // A check that settles a value told what was wrong with it.
    let (Some(mode), Some(admission), Some(ticketing_begins), Some(attendance)) =
        (mode, admission, ticketing_begins, attendance)
    else {
        return Err(errors);
    };
    errors.into_result()?;

    let mut event = match original.saved() {
        None => {
            let mut event = EventAll::default();
            event.event_id = Ulid::new();
            event.created = TimeString::now();
            event.origin = "scistarter".to_string();
            event
        }
        Some(saved) => saved.event.clone(),
    };
    let saved = original.saved().map(|saved| &saved.event);

    event.name = name.to_string();
    event.description = kept_text(&form.description, saved.map(|saved| &*saved.description));
    event.presenter = form.presenter.trim().to_string();
    event.image = form.image.trim().to_string();
    event.image_credit = form.image_credit.trim().to_string();
    event.url = form.url.trim().to_string();
    if form.how_to_join.is_some() {
        event.how_to_join = kept_text(how_to_join, saved.map(|saved| &*saved.how_to_join));
    }
    event.ticket_url = ticket_url.to_string();
    event.registration = form.registration;
    event.ticketing_begins = kept_opening(
        ticketing_begins,
        saved.and_then(|saved| saved.ticketing_begins.as_ref()),
    );
    event.admission = admission.admission;
    event.cost = admission.cost;
    event.limited_to = attendance.limited_to;
    event.audience = attendance.ages;
    event.tags = crate::tag::as_set_by(
        crate::tag::split(&form.tags),
        saved
            .into_iter()
            .flat_map(|saved| saved.tags.iter().map(|tag| tag.as_str())),
        is_staff,
    );

    EventLocation::settle(
        LocationInput {
            mode,
            location_name: &form.location_name,
            address: &form.address,
            city: &form.city,
            state: &form.state,
            zip: &form.zip,
            country: &form.country,
            latitude: &form.latitude,
            longitude: &form.longitude,
            location_description: &form.location_description,
            regions: &form.regions,
            venues: answered_venue(&form.venue).as_slice(),
        },
        original.saved().map(|saved| &saved.address),
    )
    .apply_to(&mut event);

    event.instances = instances.into_boxed_slice();

    Ok(event)
}

/// What `event` picks from each of its lists, as `form` ticks them: only the
/// values each list knows, with what `original` was saved picking kept
/// though since deprecated; the value saying an event is held online exactly
/// when it is; and a new event's ages, when it names none.
pub async fn pick_choices(
    event: &mut EventAll,
    form: &EventForm,
    original: &Original,
) -> Result<(), anyhow::Error> {
    let online = OrreryValue::EVENT_ONLINE.find().await?;
    if online.is_none() {
        tracing::warn!(
            "No event type has orrery's id for Online, {}; the event is saved without it",
            OrreryValue::EVENT_ONLINE.id
        );
    }

    let mut types = event_type_picks(form, online.as_ref());
    for list in ChoiceList::EVENT_TYPES {
        let picked = types.remove(&list).unwrap_or_default();
        let known = ChoiceValue::known(list, picked, original.kept(list)).await?;
        if let Some(picks) = event.picks_mut(list) {
            *picks = known;
        }
    }
    event.topics = ChoiceValue::known(
        ChoiceList::Topic,
        form.topics.iter().cloned(),
        original.kept(ChoiceList::Topic),
    )
    .await?;

    let ages = ChoiceValue::known(
        ChoiceList::Audience,
        std::mem::take(&mut event.audience),
        original.kept(ChoiceList::Audience),
    )
    .await?;
    event.audience = match original {
        Original::New => {
            crate::event::ages_for_new_event(Attendance::of(&event.limited_to), ages).await?
        }
        Original::Saved(_) => ages,
    };
    Ok(())
}

/// What a submission picks from each event-type list: the formats and
/// programs ticked, the kinds of venue ticked when the event is held at an
/// address, and `online`, the value saying an event is held online, exactly
/// when it is, whichever list that value is in.
pub(super) fn event_type_picks(
    form: &EventForm,
    online: Option<&ChoiceValue>,
) -> BTreeMap<ChoiceList, BTreeSet<String>> {
    let at_address = form.location_mode.is_some_and(LocationMode::at_address);
    let mut picks = BTreeMap::from([
        (
            ChoiceList::EventFormat,
            form.formats.iter().cloned().collect(),
        ),
        (
            ChoiceList::EventProgram,
            form.programs.iter().cloned().collect(),
        ),
        (
            ChoiceList::EventVenue,
            if at_address {
                answered_venue(&form.venue).into_iter().collect()
            } else {
                BTreeSet::new()
            },
        ),
    ]);

    if let Some(online) = online {
        settle_online(
            picks.entry(online.list).or_default(),
            online,
            form.location_mode == Some(LocationMode::Online),
        );
    }

    picks
}

/// A rich-text field as submitted, or, left as the form showed it, as it is
/// `stored`, in whatever form that is ([`crate::rich_text::editable`]).
fn kept_text(submitted: &str, stored: Option<&str>) -> String {
    match stored {
        Some(stored) if crate::rich_text::editable(stored).trim() == submitted.trim() => {
            stored.to_string()
        }
        _ => submitted.trim().to_string(),
    }
}

/// When registration opens, as the form gives it, or, left as the form showed
/// it (to the minute), as it is `stored`.
fn kept_opening(given: Option<Timestamp>, stored: Option<&TimeString>) -> Option<TimeString> {
    let minute = |at: Timestamp| at.as_second().div_euclid(60);
    let stored_at = stored.and_then(|stored| stored.parse::<Timestamp>().ok());
    match (given, stored_at) {
        (Some(given), Some(stored_at)) if minute(given) == minute(stored_at) => stored.cloned(),
        (given, _) => given.map(TimeString::from),
    }
}

/// The contact of an event added by the account `user_id`: the account
/// itself, by its full name, or its email address when it gave no name, as
/// orrery's `entity_save` makes the adding account an added event's contact.
pub(crate) async fn account_contact(user_id: Ulid) -> Result<Contact, anyhow::Error> {
    let info: UserEmailInfo =
        request("user.info.email_info", UserEmailInfoRequest { user_id }).await?;
    Ok(contact_of_account(&info))
}

/// The contact person `info`'s account is.
pub(super) fn contact_of_account(info: &UserEmailInfo) -> Contact {
    let full_name = format!("{} {}", info.first_name.trim(), info.last_name.trim());
    let full_name = full_name.trim();
    Contact {
        contact_id: Ulid::new(),
        role: ContactRole::ContactPerson,
        name: Some(if full_name.is_empty() {
            info.primary_email.clone()
        } else {
            full_name.to_string()
        }),
        affiliation: None,
        email: info.primary_email.clone(),
        phone: None,
        address: None,
        url: None,
    }
}

/// The form's control a refusal is about.
fn refused(refusal: Refusal) -> FormError {
    refused_in_row(refusal, 0)
}

/// The form's controls a refusal is about, a date's in date/time row `row`.
fn refused_in_row(refusal: Refusal, row: usize) -> FormError {
    refusal.into_form_error(row)
}
