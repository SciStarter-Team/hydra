//! Checking a submission of the event form, and building the event it saves.
//!
//! The form is judged against its [`Original`]: nothing, for a new event, or
//! the event as it is saved, reloaded for every submission and every check,
//! for an edit. A saved value left as it was is kept just so, even when a new
//! event would be refused it, as orrery's event form keeps it: a date that
//! has passed, a missing cover image, an event without topics, a price never
//! given, an event saved without ages, deprecated event types and
//! audiences, staff's own tags, and when registration opens.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use common::{
    message::user::{UserEmailInfo, UserEmailInfoRequest},
    service::request,
    timestring::TimeString,
};
use jiff::{Zoned, tz::TimeZone};
use ulid::Ulid;

use super::values::EventForm;
use crate::{
    add::related::Finds,
    audience::form::{AudienceAnswers, AudienceChoices},
    choice::{ChoiceList, ChoiceValue, NOTHING_KEPT},
    component::floating_field::{FormError, FormErrors},
    contact::{Contact, ContactRole},
    event::{
        EventInstance,
        admission::{Admission, EventAdmission},
        all::EventAll,
        description::whole_description,
        location::{EventLocation, LocationInput, SavedAddress, answered_venue},
        rules::{self, DateRow, Refusal, RowReading},
    },
    peering::LoadStorePeered,
    project::location::{LocationMode, PlaceGiven},
    rewrite::Described,
    social_accounts::Account,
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
    /// The events under it, part of it or of one under it, which it can't
    /// be part of.
    pub below: Vec<Ulid>,
    /// The names of the larger event and the projects it links to, by id.
    pub related_names: HashMap<Ulid, String>,
}

impl Saved {
    /// What it says of itself, how to take part included, which the form
    /// edits as its description.
    pub fn description(&self) -> String {
        whole_description(&self.event.description, &self.event.how_to_join)
    }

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
        let linked: Vec<Ulid> = event
            .part_of
            .iter()
            .chain(event.projects.iter())
            .copied()
            .collect();
        Ok(Saved {
            zone: crate::event::zone::of_event(&id).await?,
            address: SavedAddress::of_event(&id).await?,
            below: crate::event::part_of::below(event_id).await?,
            related_names: crate::add::related::names(&linked).await?,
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

    /// Who it was saved for, as its form asked it, with `choices` the lists
    /// it's asked from.
    pub fn saved_audience(&self, choices: &AudienceChoices) -> Option<AudienceAnswers> {
        self.saved().map(|saved| {
            AudienceAnswers::saved(
                Described::Event,
                &saved.event.saved_audience(),
                &choices.bands,
            )
        })
    }

    /// The answer to "Admission" it was saved with, which goes on being
    /// offered.
    pub fn kept_admission(&self) -> Option<Admission> {
        self.saved().and_then(|saved| saved.event.admission)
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
/// staff's own tags; anyone else keeps those saved. Who it's for is chosen
/// from `audience`.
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
    audience: &AudienceChoices,
) -> Result<EventAll, FormErrors> {
    let mut errors = FormErrors::new();

    errors.take(
        rules::name(&form.name, original.stored(|event| event.name.as_str())).map_err(refused),
    );
    let name = form.name.trim();

    // Read the date/time rows, each with the row it's in, noting whether any
    // was filled in at all, passing or not, and whether any among others was
    // left blank, which is told instead of there being no dates. A saved
    // date left as it was is kept as saved, looked up by the row, never read
    // back from the form.
    let now = Zoned::now();
    let mut instances = Vec::new();
    let mut dated = false;
    let mut blank = false;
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
            Ok(RowReading::Blank) => {
                if let Err(refusal) = rules::blank_row(form.instances.len()) {
                    blank = true;
                    errors.push(refused_in_row(refusal, row));
                }
            }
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
    if !blank {
        errors.take(rules::some_date(dated).map_err(|refusal| refused_in_row(refusal, 0)));
    }

    let mode = errors.take(rules::mode(form.location_mode).map_err(refused));
    if let Some(mode) = mode {
        errors.take(
            rules::place(
                mode,
                PlaceGiven {
                    location_name: &form.location_name,
                    address: &form.address,
                    city: &form.city,
                    latitude: &form.latitude,
                    longitude: &form.longitude,
                    place_query: &form.place_query,
                },
            )
            .map_err(refused),
        );
        errors.take(rules::area(mode, &form.regions, &form.location_description).map_err(refused));
    }

    // Event links & registration, the section after "When and where".
    let stored_ticket_url = original.stored(|event| event.ticket_url.as_str());
    let ticket_url =
        rules::settled_ticket_link(&form.ticket_url, form.registration, stored_ticket_url);
    if let Some(mode) = mode {
        errors.take(
            rules::way_to_join(mode, &form.url, ticket_url, form.registration).map_err(refused),
        );
    }

    errors
        .take(rules::link(&form.url, original.stored(|event| event.url.as_str())).map_err(refused));
    errors.take(
        rules::ticket_link(ticket_url, form.registration, stored_ticket_url).map_err(refused),
    );

    // Event details, the section after "Event links & registration".
    errors.take(
        rules::image(&form.image, original.stored(|event| event.image.as_str())).map_err(refused),
    );
    errors.take(rules::description(&form.description).map_err(refused));

    // Who can participate, the section after "Event details".
    let answers = form.audience_answers();
    answers.check(
        &mut errors,
        Described::Event,
        audience,
        original.saved_audience(audience).as_ref(),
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

    // Related projects and events, the section after "Help people discover
    // your event".
    let part_of = form.part_of();
    errors.take(
        rules::part_of(
            part_of
                .as_ref()
                .and_then(|picked| Some((picked.ulid()?, picked.name.as_str()))),
            original
                .saved()
                .map(|saved| (saved.event.event_id, saved.below.as_slice())),
        )
        .map_err(refused),
    );

    // Its social media accounts, the last section.
    let accounts = form.accounts();
    let saved_accounts = original.saved().map(|saved| saved.event.accounts());
    accounts.check(&mut errors, |account| {
        saved_accounts.is_none_or(|saved| saved.get(account).trim() != accounts.get(account).trim())
    });

    // A check that settles a value told what was wrong with it.
    let (Some(mode), Some(admission)) = (mode, admission) else {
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
    // How to take part is part of the description the form shows, so it's
    // saved there alone.
    let stored = original.saved().map(Saved::description);
    event.description = kept_text(&form.description, stored.as_deref());
    event.how_to_join = String::new();
    event.presenter = form.presenter.trim().to_string();
    event.image = form.image.trim().to_string();
    event.image_credit = form.image_credit.trim().to_string();
    event.url = form.url.trim().to_string();
    // The accounts as they're saved, whichever way they were typed.
    event.facebook_page = Account::Facebook.kept(&form.facebook_page);
    event.instagram_page = Account::Instagram.kept(&form.instagram_page);
    event.linkedin_page = Account::LinkedIn.kept(&form.linkedin_page);
    event.twitter_name = Account::X.kept(&form.twitter_name);
    event.ticket_url = ticket_url.to_string();
    event.registration = form.registration;
    event.admission = admission.admission;
    event.cost = admission.cost;
    let kept = original
        .saved()
        .map(|saved| saved.event.saved_audience())
        .unwrap_or_default();
    event.set_audience(answers.saves(Described::Event, audience, &kept));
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
    event.part_of = part_of.and_then(|picked| picked.ulid());
    event.projects = Vec::new();
    for project in form.projects().iter().filter_map(|picked| picked.ulid()) {
        if !event.projects.contains(&project) {
            event.projects.push(project);
        }
    }

    Ok(event)
}

/// What `event` links to, as its form picked it, held to what's saved: the
/// larger event, an event, and the projects. What it was saved linking to
/// (`original`) is kept, whatever it is now.
pub async fn settle_links(event: &mut EventAll, original: &Original) -> Result<(), anyhow::Error> {
    let saved = original.saved().map(|saved| &saved.event);
    if let Some(part_of) = event.part_of
        && saved.and_then(|saved| saved.part_of) != Some(part_of)
        && Finds::Events.existing(&[part_of]).await?.is_empty()
    {
        event.part_of = None;
    }
    let existing = Finds::Projects.existing(&event.projects).await?;
    event.projects.retain(|project| {
        existing.contains(project) || saved.is_some_and(|saved| saved.projects.contains(project))
    });
    Ok(())
}

/// What `event` picks from each of its lists, as `form` ticks them: only the
/// values each list knows, with what `original` was saved picking kept
/// though since deprecated. Who it's for is settled as it's built.
pub async fn pick_choices(
    event: &mut EventAll,
    form: &EventForm,
    original: &Original,
) -> Result<(), anyhow::Error> {
    let mut types = event_type_picks(form);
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

    Ok(())
}

/// What a submission picks from each event-type list: the formats and
/// programs ticked, and the kinds of venue ticked when the event is held at
/// an address.
pub(super) fn event_type_picks(form: &EventForm) -> BTreeMap<ChoiceList, BTreeSet<String>> {
    let at_address = form.location_mode.is_some_and(LocationMode::at_address);
    BTreeMap::from([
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
    ])
}

/// A rich-text field as submitted, or, left as the form showed it, as it is
/// `stored`, in whatever form that is ([`crate::rich_text::editable`]). How
/// a browser ends the lines it sends isn't a change.
fn kept_text(submitted: &str, stored: Option<&str>) -> String {
    let lines = |text: &str| text.trim().replace("\r\n", "\n");
    match stored {
        Some(stored) if lines(&crate::rich_text::editable(stored)) == lines(submitted) => {
            stored.to_string()
        }
        _ => submitted.trim().to_string(),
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
