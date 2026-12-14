//! An event as schema.org describes one, in JSON-LD, for search engines and
//! other machines reading its page, as orrery's `event::schema_org`
//! describes it.
//!
//! An event held at a place or online on given dates is an `Event`
//! (<https://schema.org/Event>), each session one of its own, the way search
//! engines ask for an event held on several dates; they share everything
//! but their times. Search engines reject an `Event` without a `startDate`
//! or a `location`, so an event that can't give both isn't one:
//!
//! - One held "anywhere" (a campaign or a bioblitz people join wherever
//!   they are, not online) has no place to give, and naming one it isn't
//!   would mislead. It's described as what it is, a `ResearchProject`
//!   (<https://schema.org/ResearchProject>), as project pages describe
//!   projects; that type has no dates, which its page gives.
//! - One that gave no dates, or no place, is described as nothing: no type
//!   fits it better than none.

use serde_json::{Map, Value, json};

use super::{
    admission::Admission,
    detail::{EventDetail, Place, Point},
    session::{Session, iso_time},
};
use crate::{
    admin_area::{AreaKind, StandsFor},
    component::detail_page::address::Address,
};

/// The event as schema.org describes it: an `Event` for each session at
/// each of its sites (one object when that's one, else a list), an event
/// held anywhere as a `ResearchProject`, or nothing for one that gave no
/// dates or can't say where it's held.
pub fn described(event: &EventDetail) -> Option<Value> {
    if event.place == Place::Anywhere {
        return Some(Value::Object(research_project(event)));
    }

    let mut events: Vec<Value> = sites(event)
        .into_iter()
        .flat_map(|location| {
            let base = held(event, location);
            event
                .sessions
                .iter()
                .map(move |session| Value::Object(timed(base.clone(), session, event)))
        })
        .collect();
    match events.len() {
        0 => None,
        1 => events.pop(),
        _ => Some(Value::Array(events)),
    }
}

/// `base` with when `session` is: an all-day session's days, as dates; one
/// whose end its organizer didn't give says nothing of when it ends.
fn timed(
    mut base: Map<String, Value>,
    session: &Session,
    event: &EventDetail,
) -> Map<String, Value> {
    let zone = event.zone.as_ref();
    match session.days() {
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

/// What every session of an `Event` held at `location` shares.
fn held(event: &EventDetail, location: Value) -> Map<String, Value> {
    let mut described = shared(event, "Event");
    let mut set = |key: &str, value: Value| {
        described.insert(key.to_owned(), value);
    };

    // Nothing records a cancellation or a postponement.
    set("eventStatus", json!("https://schema.org/EventScheduled"));
    if let Some(mode) = attendance_mode(&event.place) {
        set("eventAttendanceMode", json!(mode));
    }
    set("location", location);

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

    if let Some(larger) = larger_event(event) {
        set("superEvent", larger);
    }

    described
}

/// An event held anywhere, as a `ResearchProject`, the way project pages
/// describe a project.
fn research_project(event: &EventDetail) -> Map<String, Value> {
    let mut described = shared(event, "ResearchProject");
    let mut set = |key: &str, value: Value| {
        described.insert(key.to_owned(), value);
    };

    if !event.presenter.is_empty() {
        set(
            "parentOrganization",
            json!({"@type": "Organization", "name": event.presenter}),
        );
    }
    // Events record no land use, so an event held anywhere is held where a
    // project held anywhere without one is.
    set("areaServed", json!(crate::project::location::ANYWHERE));

    if let Some(larger) = larger_event(event) {
        set("memberOf", larger);
    }

    described
}

/// What an event is, whatever `kind` of thing it's described as.
fn shared(event: &EventDetail, kind: &str) -> Map<String, Value> {
    let mut described = Map::new();
    let mut set = |key: &str, value: Value| {
        described.insert(key.to_owned(), value);
    };

    set("@context", json!("https://schema.org"));
    set("@type", json!(kind));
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

    let audiences = event.who.schema_org();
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

    described
}

/// The larger event it's part of, by reference
/// ([`crate::component::detail_page::parent::Parent::reference`]).
fn larger_event(event: &EventDetail) -> Option<Value> {
    event
        .part_of
        .as_ref()
        .filter(|parent| parent.is_event)
        .map(|parent| parent.reference())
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

/// Where it's held, as the `location` of each `Event` it's given as: one
/// site, its venue (with, for an event people also join online, the page
/// they join from), its page online, or its area; or, for an area across
/// borders, a site in each country it's mostly in, since Google asks for an
/// event held in several places at once to be given as one event in each.
fn sites(event: &EventDetail) -> Vec<Value> {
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
        // Named as its page names it, at the address its organizer gave or,
        // failing any, the state or country it stands for: Google asks for
        // "the most representative location" of an event held in no one
        // place.
        Place::Area {
            label,
            address,
            stands_for,
            ..
        } => {
            let name = if event.location_note.is_empty() {
                label
            } else {
                &event.location_note
            };
            let place = |address: Option<Map<String, Value>>| {
                let mut place = Map::new();
                place.insert("@type".into(), json!("Place"));
                if !name.is_empty() {
                    place.insert("name".into(), json!(name));
                }
                if let Some(address) = address {
                    place.insert("address".into(), Value::Object(address));
                }
                place
            };

            let addresses: Vec<Map<String, Value>> = match postal_address(address) {
                Some(typed) => vec![typed],
                None => stands_for.iter().map(represented).collect(),
            };
            if addresses.is_empty() {
                let unaddressed = place(None);
                return if unaddressed.len() == 1 {
                    Vec::new()
                } else {
                    vec![Value::Object(unaddressed)]
                };
            }
            addresses
                .into_iter()
                .map(|address| Value::Object(place(Some(address))))
                .collect()
        }
        Place::Venue {
            address: venue,
            point,
            also_online,
        } => {
            let address = postal_address(venue).unwrap_or_else(|| postal(&[]));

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

            if *also_online {
                vec![json!([Value::Object(place), online()])]
            } else {
                vec![Value::Object(place)]
            }
        }
    }
}

/// The parts of `address` given, as a `PostalAddress`; nothing when none
/// is. Its name, a venue's, is the place's, not the address's.
fn postal_address(address: &Address) -> Option<Map<String, Value>> {
    let parts = [
        ("streetAddress", address.street.as_str()),
        ("addressLocality", address.city.as_str()),
        ("addressRegion", address.state.as_str()),
        ("postalCode", address.zip.as_str()),
        ("addressCountry", address.country.as_str()),
    ];
    if parts.iter().all(|(_, value)| value.is_empty()) {
        return None;
    }
    Some(postal(&parts))
}

/// A `PostalAddress` of the `parts` given (those not empty).
fn postal(parts: &[(&str, &str)]) -> Map<String, Value> {
    let mut address = Map::new();
    address.insert("@type".into(), json!("PostalAddress"));
    for (key, value) in parts {
        if !value.is_empty() {
            address.insert((*key).into(), json!(value));
        }
    }
    address
}

/// The state or country an area stands for, as an address: a state in its
/// country, a country alone. A country is given by its ISO code, as search
/// engines prefer, or by name for the few that have none.
fn represented(stands_for: &StandsFor) -> Map<String, Value> {
    let country = if stands_for.country_code.is_empty() {
        stands_for.country.as_str()
    } else {
        stands_for.country_code.as_str()
    };
    match stands_for.kind {
        AreaKind::State => postal(&[
            ("addressRegion", stands_for.name.as_str()),
            ("addressCountry", country),
        ]),
        AreaKind::Country => postal(&[("addressCountry", country)]),
    }
}

/// How to get in, when the event takes registrations at a link: where,
/// and what it costs, as the organizer wrote it. A free event's price is
/// nothing, in any currency; any other is free text, so it's described
/// rather than given as a number. Nothing records whether places are left
/// or when registration opens, so `availability` and `validFrom` aren't
/// given.
fn offer(event: &EventDetail) -> Option<Value> {
    let url = event.ticket_url()?;
    let mut offer = Map::new();
    offer.insert("@type".into(), json!("Offer"));
    offer.insert("url".into(), json!(url));
    if event.admission.admission == Some(Admission::Free) {
        offer.insert("price".into(), json!(0));
        offer.insert("priceCurrency".into(), json!("USD"));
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
    use crate::{
        component::detail_page::parent::Parent,
        event::{markdown::tests::beach_hike, session::tests::session},
    };

    #[test]
    fn an_event_of_one_session_is_one_event_on_its_own_clocks() {
        let event = described(&beach_hike()).unwrap();

        check!(event["@type"] == "Event");
        check!(event["startDate"] == "2026-11-25T11:30:00-05:00");
        check!(event["endDate"] == "2026-11-25T12:30:00-05:00");
        check!(event["eventAttendanceMode"] == "https://schema.org/OfflineEventAttendanceMode");
        check!(event["location"]["address"]["postalCode"] == "11933");
        check!(event["location"]["geo"]["latitude"] == 40.96);
        check!(event["isAccessibleForFree"] == true);
        check!(event["offers"]["url"] == "https://example.org/tickets");
        check!(event["offers"]["description"] == "Free");
        check!(event["offers"]["price"] == 0);
        check!(event["offers"]["priceCurrency"] == "USD");
        check!(event["keywords"] == "beach survey, marine_debris");
        check!(event["about"][1]["name"] == "Animals");
    }

    #[test]
    fn each_session_is_an_event_of_its_own() {
        let mut event = beach_hike();
        event
            .sessions
            .push(session("2026-12-02T16:30:00Z", "2026-12-02T17:30:00Z"));

        let described = described(&event).unwrap();

        check!(described.as_array().map(Vec::len) == Some(2));
        check!(described[1]["startDate"] == "2026-12-02T11:30:00-05:00");
        check!(described[1]["name"] == "Beach Hike: Citizen Science");
    }

    #[test]
    fn an_all_day_session_is_dated_by_its_days() {
        let mut event = beach_hike();
        event.sessions = vec![session("2026-12-19T05:00:00Z", "2026-12-21T04:59:00Z")];
        let described = described(&event).unwrap();

        check!(described["startDate"] == "2026-12-19");
        check!(described["endDate"] == "2026-12-20");
    }

    #[test]
    fn a_session_with_no_end_has_no_end_date() {
        let mut event = beach_hike();
        event.sessions = vec![session("2026-11-25T16:30:00Z", "2026-11-25T16:30:00Z")];

        check!(described(&event).unwrap().get("endDate").is_none());
    }

    #[test]
    fn a_virtual_event_is_joined_at_its_webpage() {
        let mut event = beach_hike();
        event.place = Place::Virtual;
        event.url = Some("https://example.org/join".into());

        let described = described(&event).unwrap();

        check!(described["eventAttendanceMode"] == "https://schema.org/OnlineEventAttendanceMode");
        check!(described["location"]["@type"] == "VirtualLocation");
        check!(described["location"]["url"] == "https://example.org/join");
    }

    #[test]
    fn an_event_without_dates_or_a_place_has_no_structured_data() {
        let mut undated = beach_hike();
        undated.sessions.clear();
        let mut unplaced = beach_hike();
        unplaced.place = Place::Unstated;

        check!(described(&undated) == None);
        check!(described(&unplaced) == None);
    }

    fn snow_campaign() -> Parent {
        Parent {
            name: "Snow Campaign".into(),
            path: "/events/snow-campaign".into(),
            is_event: true,
            sessions: Vec::new(),
        }
    }

    #[test]
    fn an_event_held_anywhere_is_a_research_project() {
        let mut event = beach_hike();
        event.place = Place::Anywhere;
        event.part_of = Some(snow_campaign());
        let described = described(&event).unwrap();
        let site = crate::component::detail_page::markdown::site();

        check!(described["@type"] == "ResearchProject");
        check!(described["name"] == "Beach Hike: Citizen Science");
        check!(described["parentOrganization"]["@type"] == "Organization");
        check!(described["areaServed"] == "Global, anywhere on the planet");
        check!(described["memberOf"]["@id"] == format!("{site}/events/snow-campaign"));
        for event_only in ["startDate", "location", "offers", "organizer", "superEvent"] {
            check!(described.get(event_only) == None, "{event_only}");
        }
    }

    #[test]
    fn the_larger_event_is_named_by_reference() {
        let mut event = beach_hike();
        event.part_of = Some(snow_campaign());
        let url = format!(
            "{}/events/snow-campaign",
            crate::component::detail_page::markdown::site()
        );

        check!(
            described(&event).unwrap()["superEvent"]
                == json!({"@id": url, "name": "Snow Campaign", "url": url})
        );
    }

    /// An event held in an area of the given parts.
    fn in_area(address: Address, stands_for: Vec<StandsFor>) -> EventDetail {
        let mut event = beach_hike();
        event.place = Place::Area {
            label: "Massachusetts".into(),
            coverage: None,
            address,
            stands_for,
        };
        event.location_note = "Salem Sound".into();
        event
    }

    fn country(name: &str, code: &str) -> StandsFor {
        StandsFor {
            kind: AreaKind::Country,
            name: name.into(),
            country: name.into(),
            country_code: code.into(),
        }
    }

    #[test]
    fn an_area_is_at_the_state_it_stands_for() {
        let massachusetts = StandsFor {
            kind: AreaKind::State,
            name: "Massachusetts".into(),
            country: "United States of America".into(),
            country_code: "US".into(),
        };
        let described = described(&in_area(Address::default(), vec![massachusetts])).unwrap();

        check!(
            described["location"]
                == json!({
                    "@type": "Place",
                    "name": "Salem Sound",
                    "address": {
                        "@type": "PostalAddress",
                        "addressRegion": "Massachusetts",
                        "addressCountry": "US",
                    },
                })
        );
    }

    #[test]
    fn a_country_without_a_code_is_named() {
        let described = described(&in_area(
            Address::default(),
            vec![country("Somaliland", "")],
        ))
        .unwrap();

        check!(
            described["location"]["address"]
                == json!({"@type": "PostalAddress", "addressCountry": "Somaliland"})
        );
    }

    #[test]
    fn the_address_an_organizer_gave_an_area_comes_first() {
        let typed = Address {
            city: "Salem".into(),
            state: "MA".into(),
            ..Address::default()
        };
        let described = described(&in_area(
            typed,
            vec![country("United States of America", "US")],
        ))
        .unwrap();

        check!(
            described["location"]["address"]
                == json!({
                    "@type": "PostalAddress",
                    "addressLocality": "Salem",
                    "addressRegion": "MA",
                })
        );
    }

    #[test]
    fn an_area_standing_for_nowhere_is_named_alone() {
        let described = described(&in_area(Address::default(), Vec::new())).unwrap();

        check!(described["location"] == json!({"@type": "Place", "name": "Salem Sound"}));
    }

    #[test]
    fn an_area_across_borders_is_an_event_in_each_country() {
        let mut event = in_area(
            Address::default(),
            vec![
                country("United States of America", "US"),
                country("Canada", "CA"),
            ],
        );
        event
            .sessions
            .push(session("2026-12-02T16:30:00Z", "2026-12-02T17:30:00Z"));
        let Some(Value::Array(events)) = described(&event) else {
            panic!("two countries and two sessions are a list");
        };

        let held: Vec<(Value, Value)> = events
            .iter()
            .map(|event| {
                (
                    event["location"]["address"]["addressCountry"].clone(),
                    event["startDate"].clone(),
                )
            })
            .collect();
        check!(
            held == vec![
                (json!("US"), json!("2026-11-25T11:30:00-05:00")),
                (json!("US"), json!("2026-12-02T11:30:00-05:00")),
                (json!("CA"), json!("2026-11-25T11:30:00-05:00")),
                (json!("CA"), json!("2026-12-02T11:30:00-05:00")),
            ]
        );
    }

    #[test]
    fn a_venue_also_online_is_one_event_at_both() {
        let mut event = beach_hike();
        if let Place::Venue { also_online, .. } = &mut event.place {
            *also_online = true;
        }
        let described = described(&event).unwrap();

        check!(described["location"].as_array().map(Vec::len) == Some(2));
        check!(described["location"][1]["@type"] == "VirtualLocation");
    }

    #[test]
    fn only_a_free_events_offer_has_a_price() {
        let mut event = beach_hike();
        event.admission.admission = Some(Admission::Paid);
        let offer = &described(&event).unwrap()["offers"];

        check!(offer.get("price") == None);
        check!(offer.get("priceCurrency") == None);
    }
}
