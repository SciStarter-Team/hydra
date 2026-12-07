//! An event as schema.org describes one (<https://schema.org/Event>), in
//! JSON-LD, for search engines and other machines reading its page, as
//! orrery's `event::schema_org` describes it. Each session is an event of
//! its own, the way search engines ask for an event held on several dates;
//! they share everything but their times.

use jiff::Timestamp;
use serde_json::{Map, Value, json};

use super::{
    admission::Admission,
    detail::{EventDetail, Place, Point},
    session::{Session, iso_time},
};

/// The event's sessions, each as a schema.org `Event`: one object for an
/// event of one session (or of none, which hasn't said when), else a list.
pub fn events(event: &EventDetail) -> Value {
    let base = described(event);
    if event.sessions.len() <= 1 {
        return Value::Object(timed(base, event.sessions.first(), event));
    }

    Value::Array(
        event
            .sessions
            .iter()
            .map(|session| Value::Object(timed(base.clone(), Some(session), event)))
            .collect(),
    )
}

/// `base` with when `session` is, if there's one.
fn timed(
    mut base: Map<String, Value>,
    session: Option<&Session>,
    event: &EventDetail,
) -> Map<String, Value> {
    let zone = event.zone.as_ref();
    let Some(session) = session else {
        return base;
    };
    match session.days() {
        // An all-day session's days, as dates.
        Some(days) => {
            base.insert("startDate".into(), json!(days.first.to_string()));
            base.insert("endDate".into(), json!(days.last.to_string()));
        }
        None => {
            base.insert("startDate".into(), json!(iso_time(session.begin, zone)));
            if let Some(end) = session.given_end() {
                base.insert("endDate".into(), json!(iso_time(end, zone)));
            }
        }
    }
    base
}

/// What every session shares.
fn described(event: &EventDetail) -> Map<String, Value> {
    let mut described = Map::new();
    let mut set = |key: &str, value: Value| {
        described.insert(key.to_owned(), value);
    };

    set("@context", json!("https://schema.org"));
    set("@type", json!("Event"));
    set("name", json!(event.name));
    set("url", json!(event.page_url()));
    if !event.image.is_empty() {
        set("image", json!([event.image]));
    }

    let description = crate::rich_text::plain_text(&event.description);
    let description = description.trim();
    if !description.is_empty() {
        set("description", json!(description));
    }

    // Nothing records a cancellation or a postponement.
    set("eventStatus", json!("https://schema.org/EventScheduled"));
    if let Some(mode) = attendance_mode(&event.place) {
        set("eventAttendanceMode", json!(mode));
    }
    let locations = locations(event);
    match locations.len() {
        0 => {}
        1 => set("location", locations.into_iter().next().unwrap_or_default()),
        _ => set("location", Value::Array(locations)),
    }

    // Whether the presenter is a person or an organization isn't recorded;
    // nearly all are organizations.
    if !event.presenter.is_empty() {
        set(
            "organizer",
            json!({"@type": "Organization", "name": event.presenter}),
        );
    }

    if event.admission.admission == Some(Admission::Free) {
        set("isAccessibleForFree", json!(true));
    }
    if let Some(offer) = offer(event) {
        set("offers", offer);
    }

    let mut audiences: Vec<Value> = Vec::new();
    if !event.limited_to.is_empty() {
        audiences.push(json!({"@type": "Audience", "audienceType": event.limited_to}));
    }
    for ages in &event.ages {
        audiences.push(json!({"@type": "Audience", "audienceType": ages.name}));
    }
    if !audiences.is_empty() {
        set("audience", Value::Array(audiences));
    }

    if !event.topics.is_empty() {
        let topics: Vec<Value> = event
            .topics
            .iter()
            .map(|topic| json!({"@type": "Thing", "name": topic.name}))
            .collect();
        set("about", Value::Array(topics));
    }
    if !event.tags.is_empty() {
        set("keywords", json!(event.tags.join(", ")));
    }

    // Hydra's events are part only of other events.
    if let Some(larger) = &event.part_of {
        set(
            "superEvent",
            json!({
                "@type": "Event",
                "name": larger.name,
                "url": format!(
                    "{}{}",
                    crate::component::detail_page::markdown::site(),
                    larger.path
                ),
            }),
        );
    }

    described
}

/// How people attend, when the event says.
fn attendance_mode(place: &Place) -> Option<&'static str> {
    match place {
        Place::Virtual => Some("https://schema.org/OnlineEventAttendanceMode"),
        Place::Venue {
            also_online: true, ..
        } => Some("https://schema.org/MixedEventAttendanceMode"),
        Place::Venue { .. } | Place::Area { .. } => {
            Some("https://schema.org/OfflineEventAttendanceMode")
        }
        Place::Anywhere | Place::Unstated => None,
    }
}

/// Where it's held: its venue, its area, and, for an event people join
/// online, the page they join from.
fn locations(event: &EventDetail) -> Vec<Value> {
    let online = || {
        let url = event
            .url
            .clone()
            .or_else(|| event.ticket_url().map(str::to_string))
            .unwrap_or_else(|| event.page_url());
        json!({"@type": "VirtualLocation", "url": url})
    };

    match &event.place {
        Place::Unstated | Place::Anywhere => Vec::new(),
        Place::Virtual => vec![online()],
        Place::Area { label, .. } => {
            let name = if event.location_note.is_empty() {
                label.clone()
            } else {
                event.location_note.clone()
            };
            if name.is_empty() {
                Vec::new()
            } else {
                vec![json!({"@type": "Place", "name": name})]
            }
        }
        Place::Venue {
            address: venue,
            point,
            also_online,
        } => {
            let mut address = Map::new();
            address.insert("@type".into(), json!("PostalAddress"));
            for (key, value) in [
                ("streetAddress", &venue.street),
                ("addressLocality", &venue.city),
                ("addressRegion", &venue.state),
                ("postalCode", &venue.zip),
                ("addressCountry", &venue.country),
            ] {
                if !value.is_empty() {
                    address.insert(key.into(), json!(value));
                }
            }

            let mut place = Map::new();
            place.insert("@type".into(), json!("Place"));
            let name = if venue.name.is_empty() {
                venue.locality()
            } else {
                venue.name.clone()
            };
            if !name.is_empty() {
                place.insert("name".into(), json!(name));
            }
            place.insert("address".into(), Value::Object(address));
            if let Some(Point {
                latitude,
                longitude,
            }) = point
            {
                place.insert(
                    "geo".into(),
                    json!({
                        "@type": "GeoCoordinates",
                        "latitude": latitude,
                        "longitude": longitude,
                    }),
                );
            }

            let mut locations = vec![Value::Object(place)];
            if *also_online {
                locations.push(online());
            }
            locations
        }
    }
}

/// How to get in, when the event takes registrations at a link: where,
/// from when, and what it costs, as the organizer wrote it. The price is
/// free text, so it's described rather than given as a number.
fn offer(event: &EventDetail) -> Option<Value> {
    let url = event.ticket_url()?;
    let mut offer = Map::new();
    offer.insert("@type".into(), json!("Offer"));
    offer.insert("url".into(), json!(url));
    if let Some(opens) = event
        .registration
        .ticketing_begins
        .as_ref()
        .and_then(|at| at.parse::<Timestamp>().ok())
    {
        offer.insert(
            "validFrom".into(),
            json!(iso_time(opens, event.zone.as_ref())),
        );
    }
    if let Some(admission) = event.admission.text() {
        offer.insert("description".into(), json!(admission));
    }
    Some(Value::Object(offer))
}

#[cfg(test)]
mod tests {
    use assert2::check;

    use super::*;
    use crate::event::{markdown::tests::beach_hike, session::tests::session};

    #[test]
    fn an_event_of_one_session_is_one_event_on_its_own_clocks() {
        let event = events(&beach_hike());

        check!(event["@type"] == "Event");
        check!(event["startDate"] == "2026-11-25T11:30:00-05:00");
        check!(event["endDate"] == "2026-11-25T12:30:00-05:00");
        check!(event["eventAttendanceMode"] == "https://schema.org/OfflineEventAttendanceMode");
        check!(event["location"]["address"]["postalCode"] == "11933");
        check!(event["location"]["geo"]["latitude"] == 40.96);
        check!(event["isAccessibleForFree"] == true);
        check!(event["offers"]["url"] == "https://example.org/tickets");
        check!(event["offers"]["description"] == "Free");
        check!(event["keywords"] == "beach survey, marine_debris");
        check!(event["about"][1]["name"] == "Animals");
    }

    #[test]
    fn each_session_is_an_event_of_its_own() {
        let mut event = beach_hike();
        event
            .sessions
            .push(session("2026-12-02T16:30:00Z", "2026-12-02T17:30:00Z"));

        let described = events(&event);

        check!(described.as_array().map(Vec::len) == Some(2));
        check!(described[1]["startDate"] == "2026-12-02T11:30:00-05:00");
        check!(described[1]["name"] == "Beach Hike: Citizen Science");
    }

    #[test]
    fn an_all_day_session_is_dated_by_its_days() {
        let mut event = beach_hike();
        event.sessions = vec![session("2026-12-19T05:00:00Z", "2026-12-21T04:59:00Z")];
        let described = events(&event);

        check!(described["startDate"] == "2026-12-19");
        check!(described["endDate"] == "2026-12-20");
    }

    #[test]
    fn a_session_with_no_end_has_no_end_date() {
        let mut event = beach_hike();
        event.sessions = vec![session("2026-11-25T16:30:00Z", "2026-11-25T16:30:00Z")];

        check!(events(&event).get("endDate").is_none());
    }

    #[test]
    fn a_virtual_event_is_joined_at_its_webpage() {
        let mut event = beach_hike();
        event.place = Place::Virtual;
        event.url = Some("https://example.org/join".into());

        let described = events(&event);

        check!(described["eventAttendanceMode"] == "https://schema.org/OnlineEventAttendanceMode");
        check!(described["location"]["@type"] == "VirtualLocation");
        check!(described["location"]["url"] == "https://example.org/join");
    }
}
