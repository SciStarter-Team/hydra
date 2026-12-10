//! POST /api/event/add: add the event a partner's `guid` names, or update it,
//! as the event form would, as orrery's `event_add` does. The record is the
//! event form's fields, each under the key it's saved by and read as the
//! schema page describes it ([`crate::schema::fields::EVENT`]). A new event
//! is the API key's account's, which is its contact, and waits for
//! SciStarter's review, as one added through the form does.

use std::collections::BTreeMap;

use anyhow::Error;
use common::{
    message::{
        log::PageChange,
        user::{ValidateApiKeyRequest, ValidateApiKeyResponse},
    },
    service::request,
    shared::db,
    timestring::TimeString,
};
use poem::{IntoResponse, Response, handler, web::Json};
use serde_json::{Map, Value};
use ulid::Ulid;

use super::{answered, api_field_refusal, api_refusal, api_text};
use crate::{
    api::fields::{Fixed, Kind, Notes, Picked, Read, Refused},
    audience::{AgeBands, SentAudience},
    choice::{ChoiceList, ChoiceLists, ChoiceValue},
    edit_access::Page,
    event::{
        EventInstance,
        admission::Admission,
        all::{EventAll, persist_new_event},
        registration::Registration,
    },
    page_change::Stored,
    peering::LoadStorePeered,
    project::location::{ANYWHERE, AT_AN_ADDRESS, IN_A_RANGE},
    schema::fields::{Api, EVENT},
    submission::Submission,
};

/// What event_add drops unread: what SciStarter keeps of an event itself,
/// which a sender copying an event's record back may send along.
const EVENT_OWN_KEYS: &[&str] = &[
    "slug",
    "value",
    "id",
    "legacy_id",
    "box",
    "link",
    "type",
    "publish",
    "created",
    "updated",
    "component",
    "_metadata",
    "authoritative",
    "redirect",
    "circuit_id",
];

/// How many dates an event is sent: `begin`/`end`, then `begin1`/`end1`
/// through `begin19`/`end19`.
const DATE_SLOTS: usize = 20;

/// The keys of date slot `slot`'s start and end.
fn slot_keys(slot: usize) -> (String, String) {
    match slot {
        0 => ("begin".to_string(), "end".to_string()),
        slot => (format!("begin{slot}"), format!("end{slot}")),
    }
}

/// The fields event_add reads apart from the rest: the dates, which come in
/// slots, and the "Event type" values, which are settled against where the
/// event is held.
const READ_APART: &[&str] = &["begin", "end", "event_type"];

/// The fields that decide where an event is placed, when no pin is sent.
const PLACING: &[&str] = &["address", "city", "state", "zip", "country", "regions"];

/// What of `event` decides where it's placed, as [`PLACING`] names it.
fn placing(event: &EventAll) -> [Option<String>; 6] {
    let text = |value: &String| Some(value.clone());
    [
        text(&event.address),
        text(&event.city),
        text(&event.state),
        text(&event.zip),
        text(&event.country),
        event.regions.clone(),
    ]
}

/// The keys of `obj` event_add doesn't read, in order.
fn ignored(obj: &Map<String, Value>) -> Vec<String> {
    let dated = |key: &str| {
        (0..DATE_SLOTS).any(|slot| {
            let (begin, end) = slot_keys(slot);
            key == begin || key == end
        })
    };
    obj.keys()
        .filter(|key| {
            EVENT.sent(key).is_none() && !dated(key) && !matches!(key.as_str(), "tags" | "image")
        })
        .cloned()
        .collect()
}

/// The dates a request sends, by slot: each slot's start and end, where
/// sent, `None` within for one sent blank.
type SentDates = BTreeMap<usize, (Option<Option<TimeString>>, Option<Option<TimeString>>)>;

/// What a request sends of the event form's fields, read.
struct Sent {
    /// The fields read by their kinds, in the order the page lists them.
    fields: Vec<(&'static str, Read)>,
    dates: SentDates,
    /// The "Event type" values, if sent.
    event_types: Option<Vec<Picked>>,
    /// An image's address, to download.
    image: String,
}

impl Sent {
    async fn read(
        obj: &Map<String, Value>,
        lists: &ChoiceLists,
        notes: &mut Notes,
    ) -> Result<Sent, Refused> {
        let mut fields = Vec::new();
        for field in EVENT.fields() {
            if field.api == Api::Not
                || field.kind == Kind::Special
                || READ_APART.contains(&field.key)
            {
                continue;
            }
            let Some(value) = obj.get(field.key) else {
                continue;
            };
            if let Some(read) = field.kind.read(field.key, value, lists, notes).await? {
                fields.push((field.key, read));
            }
        }

        let event_types = match (EVENT.field("event_type"), obj.get("event_type")) {
            (Some(field), Some(value)) => {
                match field.kind.read(field.key, value, lists, notes).await? {
                    Some(Read::Listed(picked)) => Some(picked),
                    _ => None,
                }
            }
            _ => None,
        };

        let mut dates = SentDates::new();
        for slot in 0..DATE_SLOTS {
            let (begin, end) = slot_keys(slot);
            let begin = sent_moment(obj, &begin, lists).await?;
            let end = sent_moment(obj, &end, lists).await?;
            if begin.is_some() || end.is_some() {
                dates.insert(slot, (begin, end));
            }
        }

        let image = match (Kind::Link)
            .read(
                "image",
                obj.get("image").unwrap_or(&Value::Null),
                lists,
                notes,
            )
            .await?
        {
            Some(Read::Text(image)) => image,
            _ => String::new(),
        };

        Ok(Sent {
            fields,
            dates,
            event_types,
            image,
        })
    }

    fn sent(&self, key: &str) -> bool {
        self.fields.iter().any(|(sent, _)| *sent == key)
    }
}

/// The moment sent under `key`: `None` when nothing is, `Some(None)` when
/// it's sent blank.
async fn sent_moment(
    obj: &Map<String, Value>,
    key: &str,
    lists: &ChoiceLists,
) -> Result<Option<Option<TimeString>>, Refused> {
    let Some(value) = obj.get(key) else {
        return Ok(None);
    };
    match Kind::Moment
        .read(key, value, lists, &mut Notes::default())
        .await?
    {
        Some(Read::Time(time)) => Ok(Some(time)),
        _ => Ok(Some(None)),
    }
}

fn moment_of(time: &TimeString) -> Option<jiff::Timestamp> {
    time.parse().ok()
}

/// The event's dates once `sent` is merged into `stored`, slot K being the
/// K-th of `stored` in date order, as orrery's `settle_event` holds them: an
/// end before its start is refused, and a date sent without an end ends
/// when it begins, as the form saves one with none. Slots left without a
/// start are dropped; the rest are in date order.
fn settle_dates(
    stored: &[EventInstance],
    sent: &SentDates,
) -> Result<Box<[EventInstance]>, Refused> {
    let mut held: Vec<EventInstance> = stored.to_vec();
    held.sort_by_key(|instance| moment_of(&instance.begin));
    let mut slots: Vec<(Option<TimeString>, Option<TimeString>)> = held
        .into_iter()
        .map(|instance| (Some(instance.begin), Some(instance.end)))
        .collect();
    if slots.len() < DATE_SLOTS {
        slots.resize(DATE_SLOTS, (None, None));
    }

    for (slot, (sent_begin, sent_end)) in sent {
        let (begin_key, end_key) = slot_keys(*slot);
        let (stored_begin, stored_end) = slots[*slot].clone();
        let begin = sent_begin.clone().unwrap_or(stored_begin);
        let mut end = sent_end.clone().unwrap_or(stored_end);
        if let (Some(begin), Some(end)) = (&begin, &end)
            && moment_of(end) < moment_of(begin)
        {
            return Err(Refused::new(
                &end_key,
                format!("{end_key} must not be before {begin_key}."),
            ));
        }
        if sent_begin.is_some() && sent_end.is_none() && (begin.is_none() || end.is_none()) {
            end = begin.clone();
        }
        slots[*slot] = (begin, end);
    }

    let mut instances: Vec<EventInstance> = slots
        .into_iter()
        .filter_map(|(begin, end)| {
            let begin = begin?;
            let end = end.unwrap_or_else(|| begin.clone());
            Some(EventInstance { begin, end })
        })
        .collect();
    instances.sort_by_key(|instance| moment_of(&instance.begin));
    Ok(instances.into_boxed_slice())
}

/// An "Event type" value: the list it's in, its slug, and how a partner
/// knows it.
#[derive(Debug, Clone, PartialEq, Eq)]
struct EventType {
    list: ChoiceList,
    slug: String,
    orrery_id: Option<i64>,
}

impl EventType {
    fn of(value: &ChoiceValue) -> Self {
        EventType {
            list: value.list,
            slug: value.slug.clone(),
            orrery_id: value.orrery_id,
        }
    }

    fn told(&self) -> Value {
        self.orrery_id
            .map_or_else(|| Value::from(self.slug.as_str()), Value::from)
    }
}

/// The event's "Event type" values, held to what the event form makes of
/// them, as orrery's `settle_event` holds them: a kind of venue only when
/// it's held at an address, one at most; refused if there are more. What was sent (`sent`) that doesn't fit is left out, and noted.
/// `None` when nothing deciding them was sent.
fn settle_event_types(
    event: &EventAll,
    sent: Option<Vec<EventType>>,
    touched: bool,
    lists: &ChoiceLists,
    notes: &mut Notes,
) -> Result<Option<Vec<EventType>>, Refused> {
    if !touched {
        return Ok(None);
    }
    let sent_here = sent.is_some();
    let current = sent.unwrap_or_else(|| {
        let held = [
            (ChoiceList::EventFormat, &event.formats),
            (ChoiceList::EventProgram, &event.programs),
            (ChoiceList::EventVenue, &event.venues),
        ];
        held.into_iter()
            .flat_map(|(list, slugs)| {
                slugs.iter().map(move |slug| {
                    lists
                        .get(list)
                        .iter()
                        .find(|value| value.slug == *slug)
                        .map_or_else(
                            || EventType {
                                list,
                                slug: slug.clone(),
                                orrery_id: None,
                            },
                            EventType::of,
                        )
                })
            })
            .collect()
    });

    let at_address = event.location_type == AT_AN_ADDRESS;
    let venues = current
        .iter()
        .filter(|value| value.list == ChoiceList::EventVenue)
        .count();
    if at_address && venues > 1 {
        return Err(Refused::new(
            "event_type",
            "event_type may hold one kind of venue at most.",
        ));
    }

    let mut settled = Vec::new();
    for value in current {
        if value.list == ChoiceList::EventVenue && !at_address {
            if sent_here {
                notes.leave_out("event_type", value.told());
            }
            continue;
        }
        if !settled.contains(&value) {
            settled.push(value);
        }
    }
    Ok(Some(settled))
}

/// Where an event happens, as hydra saves it, for one of orrery's
/// `location_type` answers; empty for none.
fn location_type(answer: Option<Fixed>) -> &'static str {
    match answer {
        Some(Fixed::Word("ANY")) => ANYWHERE,
        Some(Fixed::Word("AT")) => AT_AN_ADDRESS,
        Some(Fixed::Word("NEAR")) => IN_A_RANGE,
        _ => "",
    }
}

fn slugs(picked: Vec<Picked>) -> std::collections::BTreeSet<String> {
    picked
        .into_iter()
        .filter_map(|picked| match picked {
            Picked::Choice(value) => Some(value.slug),
            Picked::Entry(..) => None,
        })
        .collect()
}

/// Save what was read for the field `key` to `event`; false for a field it
/// isn't how this saves.
fn apply(event: &mut EventAll, key: &str, read: Read) -> bool {
    use Read::*;

    let word = |answer: Option<crate::api::fields::Fixed>| match answer {
        Some(crate::api::fields::Fixed::Word(word)) => word,
        _ => "",
    };
    match (key, read) {
        ("name", Text(v)) => event.name = v,
        ("origin", Text(v)) => event.origin = v,
        ("location_type", Fixed(v)) => event.location_type = location_type(v).to_string(),
        ("entirely_online", Flag(v)) => event.entirely_online = v,
        ("location_name", Text(v)) => event.location_name = v,
        ("address", Text(v)) => event.address = v,
        ("city", Text(v)) => event.city = v,
        ("state", Text(v)) => event.state = v,
        ("zip", Text(v)) => event.zip = v,
        ("country", Text(v)) => event.country = v,
        ("point", Geometry(v)) => event.point = v,
        ("regions", Geometry(v)) => event.regions = v,
        ("location_description", Text(v)) => event.location_description = v,
        ("image_url", Text(v)) => event.image = v,
        ("image_credit", Text(v)) => event.image_credit = v,
        ("description", Text(v)) => event.description = v,
        ("presenter", Text(v)) => event.presenter = v,
        ("specific_audience", Flag(v)) => event.specific_audience = v,
        ("audience_groups", Listed(v)) => event.audience_groups = slugs(v),
        ("limited_to", Text(v)) => event.limited_to = v,
        ("audience", Listed(v)) => event.audience = slugs(v),
        ("how_to_join", Text(v)) => event.how_to_join = v,
        ("url", Text(v)) => event.url = v,
        ("facebook_page", Text(v)) => event.facebook_page = v,
        ("instagram_page", Text(v)) => event.instagram_page = v,
        ("linkedin_page", Text(v)) => event.linkedin_page = v,
        ("twitter_name", Text(v)) => event.twitter_name = v,
        ("registration", Fixed(v)) => event.registration = Registration::parse(word(v)),
        ("ticket_url", Text(v)) => event.ticket_url = v,
        ("ticketing_begins", Time(v)) => event.ticketing_begins = v,
        ("admission", Fixed(v)) => event.admission = Admission::parse(word(v)),
        ("cost", Text(v)) => event.cost = v,
        ("topics", Listed(v)) => event.topics = slugs(v),
        ("tags", Tags(v)) => event.tags = v.replacing(&event.tags),
        ("projects", Related(v)) => event.projects = v,
        ("part_of", Related(v)) => event.part_of = v.first().copied(),
        _ => return false,
    }
    true
}

/// Add or update the event a partner's `guid` names. A port of orrery's
/// `event_add`.
#[handler]
pub async fn event_add(body: String) -> Result<Response, Error> {
    use poem::http::StatusCode;

    let Ok(value) = serde_json::from_str::<Value>(&body) else {
        return Ok(Json(serde_json::json!({
            "result": "error",
            "message": "Unable to parse JSON"
        }))
        .with_status(StatusCode::BAD_REQUEST)
        .into_response());
    };
    let Value::Object(mut obj) = value else {
        return Ok(api_refusal(
            StatusCode::BAD_REQUEST,
            "The body must be a JSON object",
        ));
    };

    let api_key = obj
        .remove("key")
        .and_then(|key| key.as_str().map(str::to_string))
        .unwrap_or_default();
    let validation: Option<ValidateApiKeyResponse> = if api_key.is_empty() {
        None
    } else {
        Some(request("user.api_key.validate", ValidateApiKeyRequest { api_key }).await?)
    };
    let Some((validation, api_user_id)) = validation.and_then(|validation| {
        let user_id = validation
            .user_id
            .as_deref()
            .and_then(|id| id.parse::<Ulid>().ok())
            .filter(|_| validation.valid)?;
        Some((validation, user_id))
    }) else {
        return Ok(api_refusal(StatusCode::UNAUTHORIZED, "Invalid key"));
    };

    let guid = obj
        .remove("guid")
        .as_ref()
        .and_then(api_text)
        .unwrap_or_default();
    if guid.is_empty() {
        return Ok(api_refusal(
            StatusCode::BAD_REQUEST,
            "Event GUID is required for new records",
        ));
    }

    for key in EVENT_OWN_KEYS {
        obj.remove(*key);
    }

    let existing = sqlx::query_scalar!(
        r#"SELECT event_id AS "event_id!" FROM events WHERE guid = ?
           ORDER BY created, event_id LIMIT 1"#,
        guid
    )
    .fetch_optional(db())
    .await?
    .map(|id| id.parse::<Ulid>())
    .transpose()?;

    if let Some(event_id) = existing
        && !crate::api::key_may_write(&validation, Page::Event(event_id)).await?
    {
        return Ok(api_refusal(
            StatusCode::FORBIDDEN,
            "This event already exists in the database, but you don't have permission to edit it",
        ));
    }

    let lists = ChoiceLists::load().await?;
    let mut notes = Notes::default();

    let mut event = match existing {
        Some(event_id) => EventAll::load(event_id).await?,
        None => {
            let mut event = EventAll::default();
            event.event_id = Ulid::new();
            event.created = TimeString::now();
            event.page_creator_id = api_user_id;
            event.guid = guid.clone();
            event.origin = "API".to_string();
            event
        }
    };
    let before = match existing {
        Some(event_id) => Some(Stored::of_event(event_id).await),
        None => None,
    };

    let settled = async {
        let mut sent = Sent::read(&obj, &lists, &mut notes).await?;
        if existing.is_none() && !sent.sent("location_type") {
            // A new event that says nothing of where it happens is taken to
            // happen anywhere, as a new project is.
            sent.fields
                .push(("location_type", Read::Fixed(Some(Fixed::Word("ANY")))));
        }
        let instances = settle_dates(&event.instances, &sent.dates)?;
        let touched = sent.event_types.is_some() || sent.sent("location_type");
        Ok::<_, Refused>((sent, instances, touched))
    }
    .await;
    let (mut sent, instances, touched) = match settled {
        Ok(settled) => settled,
        Err(refused) => return Ok(api_field_refusal(&refused.field, &refused.message)),
    };

    let ignored = ignored(&obj);

    // A pin is where the event's address or region put it: one that moves
    // without a new pin is placed again, as the form places it.
    let moved = PLACING.iter().any(|key| sent.sent(key)) && !sent.sent("point");
    let placed_at = placing(&event);
    let sent_audience = SentAudience {
        specific: sent.sent("specific_audience"),
        groups: sent.sent("audience_groups"),
        details: sent.sent("limited_to"),
    };

    for (key, read) in std::mem::take(&mut sent.fields) {
        let applied = apply(&mut event, key, read);
        debug_assert!(applied, "{key} is applied");
    }
    event.instances = instances;

    // Not part of itself, or of an event under it, as the form refuses it.
    if let Some(part_of) = event.part_of
        && existing.is_some()
    {
        let below = crate::event::part_of::below(event.event_id).await?;
        if crate::event::rules::part_of(Some((part_of, "")), Some((event.event_id, &below)))
            .is_err()
        {
            return Ok(api_field_refusal(
                "part_of",
                "part_of must not be the event itself, or an event part of it.",
            ));
        }
    }

    let mut audience = event.saved_audience();
    audience.settle_sent(
        sent_audience,
        existing.is_none(),
        &AgeBands::of(lists.get(ChoiceList::Audience)),
    );
    event.set_audience(audience);
    if moved && placing(&event) != placed_at {
        event.point = None;
    }

    let sent_types = sent.event_types.take().map(|picked| {
        picked
            .iter()
            .filter_map(|picked| match picked {
                Picked::Choice(value) => Some(EventType::of(value)),
                Picked::Entry(..) => None,
            })
            .collect()
    });
    match settle_event_types(&event, sent_types, touched, &lists, &mut notes) {
        Ok(Some(types)) => {
            let of = |list| {
                types
                    .iter()
                    .filter(|value| value.list == list)
                    .map(|value| value.slug.clone())
                    .collect()
            };
            event.formats = of(ChoiceList::EventFormat);
            event.programs = of(ChoiceList::EventProgram);
            event.venues = of(ChoiceList::EventVenue);
        }
        Ok(None) => {}
        Err(refused) => return Ok(api_field_refusal(&refused.field, &refused.message)),
    }

    // An image SciStarter fetches is saved as an upload is, in place of any
    // image link, as the form saves one.
    if !sent.image.is_empty() {
        match crate::upload::rehost::rehost_image_url(&sent.image, api_user_id).await {
            Some(hosted) => event.image = hosted,
            None => {
                return Ok(api_refusal(
                    StatusCode::BAD_REQUEST,
                    "Unable to load and process the event image",
                ));
            }
        }
    }

    let event_id = event.event_id;
    let slug = match before {
        None => {
            event.contacts =
                Box::new([crate::event::form::build::account_contact(api_user_id).await?]);
            event.reviewed = false;
            persist_new_event(event, api_user_id, None, false, &Submission::Submitted)
                .await?
                .slug()
                .to_string()
        }
        Some(before) => {
            event.place().await;
            event.store().await?;
            let after = Stored::of_event(event_id).await;
            before
                .log_update(
                    &after,
                    PageChange::EventEdit,
                    Some(api_user_id),
                    event_id,
                    "the API",
                )
                .await?;

            let event_id = event_id.to_string();
            sqlx::query_scalar!(
                "SELECT slug FROM entities WHERE target = ? LIMIT 1",
                event_id
            )
            .fetch_optional(db())
            .await?
            .unwrap_or(event_id)
        }
    };

    Ok(answered(
        serde_json::json!({ "result": "success", "slug": slug }),
        ignored,
        notes,
    ))
}

#[cfg(test)]
mod tests {
    use assert2::check;
    use serde_json::json;

    use super::*;

    fn at(text: &str) -> TimeString {
        TimeString::from(text.parse::<jiff::Timestamp>().unwrap())
    }

    fn instance(begin: &str, end: &str) -> EventInstance {
        EventInstance {
            begin: at(begin),
            end: at(end),
        }
    }

    #[test]
    fn a_date_sent_without_an_end_ends_when_it_begins() {
        let sent = SentDates::from([(0, (Some(Some(at("2027-03-01T15:00:00Z"))), None))]);
        let dates = settle_dates(&[], &sent).unwrap();
        check!(dates[..] == [instance("2027-03-01T15:00:00Z", "2027-03-01T15:00:00Z")]);
    }

    #[test]
    fn a_new_start_keeps_the_end_it_had() {
        let stored = [instance("2027-03-01T15:00:00Z", "2027-03-01T18:00:00Z")];
        let sent = SentDates::from([(0, (Some(Some(at("2027-03-01T16:00:00Z"))), None))]);
        let dates = settle_dates(&stored, &sent).unwrap();
        check!(dates[..] == [instance("2027-03-01T16:00:00Z", "2027-03-01T18:00:00Z")]);
    }

    #[test]
    fn an_end_before_its_start_is_refused() {
        let stored = [instance("2027-03-01T15:00:00Z", "2027-03-01T18:00:00Z")];
        let sent = SentDates::from([(0, (None, Some(Some(at("2027-03-01T14:00:00Z")))))]);
        let refused = settle_dates(&stored, &sent).unwrap_err();
        check!(refused.field == "end");
        check!(refused.message == "end must not be before begin.");
    }

    #[test]
    fn slots_are_the_stored_dates_in_order_and_a_blank_start_drops_one() {
        let stored = [
            instance("2027-05-01T15:00:00Z", "2027-05-01T18:00:00Z"),
            instance("2027-04-01T15:00:00Z", "2027-04-01T18:00:00Z"),
        ];
        let sent = SentDates::from([
            (0, (Some(None), None)),
            (2, (Some(Some(at("2027-03-01T15:00:00Z"))), None)),
        ]);
        let dates = settle_dates(&stored, &sent).unwrap();
        check!(
            dates[..]
                == [
                    instance("2027-03-01T15:00:00Z", "2027-03-01T15:00:00Z"),
                    instance("2027-05-01T15:00:00Z", "2027-05-01T18:00:00Z"),
                ]
        );
    }

    fn value(list: ChoiceList, slug: &str, orrery_id: i64) -> ChoiceValue {
        ChoiceValue::sample(list, slug, slug, Some(orrery_id))
    }

    fn types(event: &EventAll, sent: &[&ChoiceValue]) -> Result<Vec<String>, Refused> {
        let mut notes = Notes::default();
        let sent = sent.iter().map(|value| EventType::of(value)).collect();
        Ok(
            settle_event_types(event, Some(sent), true, &ChoiceLists::default(), &mut notes)?
                .unwrap()
                .into_iter()
                .map(|value| value.slug)
                .collect(),
        )
    }

    /// Where an event is held is its own to say: no type is added for one
    /// held online.
    #[test]
    fn a_virtual_event_keeps_the_types_sent() {
        let talk = value(ChoiceList::EventFormat, "talk", 404);
        let event = EventAll {
            location_type: ANYWHERE.to_string(),
            entirely_online: true,
            ..EventAll::default()
        };
        check!(types(&event, &[&talk]).unwrap() == ["talk"]);
    }

    #[test]
    fn a_venue_is_kept_only_at_an_address_and_only_one() {
        let library = value(ChoiceList::EventVenue, "library", 406);
        let park = value(ChoiceList::EventVenue, "park", 407);
        let mut event = EventAll {
            location_type: IN_A_RANGE.to_string(),
            ..EventAll::default()
        };
        check!(types(&event, &[&library]).unwrap().is_empty());
        event.location_type = AT_AN_ADDRESS.to_string();
        check!(types(&event, &[&library]).unwrap() == ["library"]);
        let refused = types(&event, &[&library, &park]).unwrap_err();
        check!(refused.field == "event_type");
    }

    #[test]
    fn what_doesnt_fit_is_told_by_orrerys_id() {
        let library = value(ChoiceList::EventVenue, "library", 406);
        let event = EventAll::default();
        let mut notes = Notes::default();
        settle_event_types(
            &event,
            Some(vec![EventType::of(&library)]),
            true,
            &ChoiceLists::default(),
            &mut notes,
        )
        .unwrap();
        check!(notes.left_out["event_type"] == [json!(406)]);
    }

    #[test]
    fn only_keys_it_reads_go_unignored() {
        let Value::Object(obj) = json!({
            "name": "n", "begin3": 1, "end19": 2, "image": "https://example.org/i.png",
            "tags": "x", "also_online": true, "begin20": 3,
        }) else {
            unreachable!()
        };
        check!(ignored(&obj) == ["also_online", "begin20"]);
    }

    /// Every field the page says the API takes is saved.
    #[tokio::test]
    async fn every_field_the_page_lists_is_saved() {
        let lists = ChoiceLists::of(ChoiceList::ALL.iter().map(|list| value(*list, "one", 1)));
        for field in EVENT.fields() {
            if field.api == Api::Not
                || field.kind == Kind::Special
                || READ_APART.contains(&field.key)
            {
                continue;
            }
            let sample = match field.kind {
                Kind::Text { .. } => json!("words"),
                Kind::Link => json!("https://example.org"),
                Kind::Account(account) => json!(account.example()),
                Kind::Flag => json!(true),
                Kind::Fixed(answers) => {
                    serde_json::from_str(&answers[answers.len() - 1].0.json()).unwrap()
                }
                Kind::Listed { .. } => json!(1),
                Kind::Moment => json!(1_800_000_000_000_i64),
                Kind::Tags => json!("birds"),
                Kind::Point | Kind::Area => {
                    let mut event = EventAll::default();
                    assert!(
                        apply(
                            &mut event,
                            field.key,
                            Read::Geometry(Some("POINT(1 2)".into()))
                        ),
                        "{} isn't saved",
                        field.key
                    );
                    continue;
                }
                // Reading one looks it up among those saved.
                Kind::Related { .. } => {
                    let mut event = EventAll::default();
                    let before = format!("{event:?}");
                    assert!(
                        apply(&mut event, field.key, Read::Related(vec![Ulid::new()])),
                        "{} isn't saved",
                        field.key
                    );
                    assert!(
                        format!("{event:?}") != before,
                        "{} changes nothing",
                        field.key
                    );
                    continue;
                }
                kind => panic!("{} is {kind:?}, which this doesn't sample", field.key),
            };
            let read = field
                .kind
                .read(field.key, &sample, &lists, &mut Notes::default())
                .await
                .unwrap()
                .unwrap();
            let mut event = EventAll::default();
            let before = format!("{event:?}");
            assert!(
                apply(&mut event, field.key, read),
                "{} isn't saved",
                field.key
            );
            assert!(
                format!("{event:?}") != before,
                "{} changes nothing",
                field.key
            );
        }
    }
}
