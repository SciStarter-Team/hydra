//! The location picker's place search (both add forms, and the forms that
//! edit what they add): places suggested as a person types, those near them
//! first, the places around the person, and a postal code for a picked
//! place that came without one. Each place offered brings its address and
//! coordinates. The same search as orrery's forms (orrery src/geo.rs and
//! src/places.rs), answering in the same JSON.
//!
//! Every lookup here spends an outside service on the visitor's behalf, so
//! each is answered only for a signed-in visitor on one of the site's own
//! pages ([`SameOrigin`]).

mod geoapify;

use poem::{
    IntoResponse, Response, handler,
    http::StatusCode,
    web::{Json, Query, RealIp},
};
use serde::{Deserialize, Serialize};

use common::message::location::{GeocodeReverseRequest, GeocodeReverseResponse};

use crate::middleware::{authorization::Authenticated, same_origin::SameOrigin};

pub use geoapify::CREDIT as PLACE_CREDIT;

/// One place a search offers: what the list shows of it, and the place.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct PlaceSuggestion {
    /// The suggestion's primary line (place or venue name, or an address).
    pub name: String,

    /// A short label for what the place is ("City", "Museum", "Address"),
    /// often the only thing telling same-named suggestions apart. May be
    /// empty. For display only; the form never stores it.
    pub kind: String,

    /// The secondary line, as the geocoder words it for the place's country:
    /// for a venue, its address ("286 Cadman Plaza West, New York, NY 11201,
    /// United States of America"), which tells same-named branches apart.
    pub context: String,

    /// The place, in fields of the suggestion's own.
    #[serde(flatten)]
    pub place: FoundPlace,
}

/// A place found, as the location picker copies it into the form's fields
/// when it's picked: its venue name, its address in parts, and where it is.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct FoundPlace {
    /// The IANA time zone at the place's coordinates (empty when unknown).
    /// Defaults the event form's time-zone selects on pick: a venue
    /// pinpoints its zone, unlike a drawn region, which may span several and
    /// deliberately gets no inference.
    pub timezone: String,

    /// Venue name for the form's `location_name` (empty for a plain address
    /// or locality).
    pub location_name: String,

    pub address: String,
    pub city: String,
    pub state: String,
    pub zip: String,
    pub country: String,
    pub latitude: f64,
    pub longitude: f64,
}

/// The fewest characters a search looks for anything with.
const SHORTEST_SEARCH: usize = 3;

/// The most places a list offers.
const MOST_OFFERED: usize = 5;

/// `suggestions` without any a person couldn't tell apart (same name, kind
/// and context; the first of each, which the geocoder ranks better, is
/// kept), and at most [`MOST_OFFERED`].
fn distinct(mut suggestions: Vec<PlaceSuggestion>) -> Vec<PlaceSuggestion> {
    let mut seen = std::collections::HashSet::new();
    suggestions.retain(|s| seen.insert((s.name.clone(), s.kind.clone(), s.context.clone())));
    suggestions.truncate(MOST_OFFERED);
    suggestions
}

/// The places around a point, for a venue picked by where the person is
/// standing: the venues within a kilometer, nearest first, then the address
/// at the point itself; at most [`MOST_OFFERED`], told apart as the search's
/// are. Each brings its place.
async fn places_near(longitude: f64, latitude: f64) -> anyhow::Result<Vec<PlaceSuggestion>> {
    let (venues, address) = tokio::join!(
        geoapify::venues_near(longitude, latitude),
        geoapify::address_at(longitude, latitude)
    );

    let mut places = distinct(venues?);
    places.truncate(MOST_OFFERED - 1);
    places.extend(address?);
    Ok(places)
}

/// The answer to a lookup asked by someone not signed in.
fn signed_out() -> Response {
    Response::builder()
        .status(StatusCode::UNAUTHORIZED)
        .finish()
}

/// The answer to a lookup the geocoder failed, logged as `what`.
fn failed(what: &str, err: anyhow::Error) -> Response {
    tracing::warn!("{what} failed: {err:#}");
    Response::builder().status(StatusCode::BAD_GATEWAY).finish()
}

#[derive(Debug, Deserialize)]
struct SearchQuery {
    #[serde(default)]
    q: String,
}

/// GET `/add/place-search?q=`: type-ahead places for the location picker,
/// best first, those near the visitor (by their network address) ranked
/// higher, none of which a person couldn't tell apart, each bringing its
/// place. A query under three characters finds nothing.
#[handler]
#[tracing::instrument]
pub async fn search(
    _: SameOrigin,
    Authenticated(user_info): Authenticated,
    RealIp(client_ip): RealIp,
    Query(query): Query<SearchQuery>,
) -> Response {
    if user_info.is_none() {
        return signed_out();
    }

    let q = query.q.trim();
    if q.chars().count() < SHORTEST_SEARCH {
        return Json(Vec::<PlaceSuggestion>::new()).into_response();
    }

    // Without a place to start from, the geocoder looks all over the world:
    // "85281" finds Japanese postal codes first.
    let around = crate::search::location::visitor(client_ip)
        .await
        .point
        .map(|point| (point.longitude, point.latitude));
    match geoapify::suggest(q, around).await {
        Ok(suggestions) => Json(distinct(suggestions)).into_response(),
        Err(err) => failed("Place search", err),
    }
}

/// A point, as a browser's geolocation or a picked place gives it.
#[derive(Debug, Deserialize)]
struct PointQuery {
    lat: f64,
    lon: f64,
}

impl PointQuery {
    fn on_earth(&self) -> bool {
        (-90.0..=90.0).contains(&self.lat) && (-180.0..=180.0).contains(&self.lon)
    }
}

/// GET `/add/places-near?lat=&lon=`: the places around the visitor, for the
/// location picker's "use my location" button, as the search lists the
/// places it finds, each bringing its place.
#[handler]
#[tracing::instrument]
pub async fn near(
    _: SameOrigin,
    Authenticated(user_info): Authenticated,
    Query(point): Query<PointQuery>,
) -> Response {
    if user_info.is_none() {
        return signed_out();
    }
    if !point.on_earth() {
        return Response::builder().status(StatusCode::BAD_REQUEST).finish();
    }

    match places_near(point.lon, point.lat).await {
        Ok(places) => Json(places).into_response(),
        Err(err) => failed("Nearby place lookup", err),
    }
}

/// GET `/add/zip-lookup?lat=&lon=`: the postal code at a picked place the
/// geocoder found none for, from user-service's `user.geocode.reverse`
/// (OpenCage, cached). Answers `{"zip": "..."}`, empty when none was found.
#[handler]
#[tracing::instrument]
pub async fn zip_lookup(
    _: SameOrigin,
    Authenticated(user_info): Authenticated,
    Query(point): Query<PointQuery>,
) -> Response {
    if user_info.is_none() {
        return signed_out();
    }
    if !point.on_earth() {
        return Response::builder().status(StatusCode::BAD_REQUEST).finish();
    }

    let response: Result<GeocodeReverseResponse, _> = common::service::request(
        "user.geocode.reverse",
        GeocodeReverseRequest {
            latitude: point.lat,
            longitude: point.lon,
        },
    )
    .await;
    match response {
        Ok(response) => Json(serde_json::json!({ "zip": response.postcode })).into_response(),
        Err(err) => failed("Postal code lookup", err.into()),
    }
}

#[cfg(test)]
mod tests {
    use assert2::check;

    use super::*;

    fn suggestion(name: &str, kind: &str, context: &str) -> PlaceSuggestion {
        PlaceSuggestion {
            name: name.into(),
            kind: kind.into(),
            context: context.into(),
            place: FoundPlace::default(),
        }
    }

    #[test]
    fn places_a_person_couldnt_tell_apart_are_offered_once() {
        let offered = distinct(vec![
            suggestion("Springfield", "City", "Illinois"),
            suggestion("Springfield", "City", "Illinois"),
            suggestion("Springfield", "County", "Illinois"),
            suggestion("Springfield", "City", "Missouri"),
            suggestion("Shelbyville", "City", "Illinois"),
            suggestion("Capital City", "City", "Illinois"),
            suggestion("Ogdenville", "City", "Illinois"),
        ]);
        let names: Vec<_> = offered
            .iter()
            .map(|s| (s.kind.as_str(), s.context.as_str()))
            .collect();
        check!(offered.len() == MOST_OFFERED);
        check!(
            names[..3]
                == [
                    ("City", "Illinois"),
                    ("County", "Illinois"),
                    ("City", "Missouri")
                ]
        );
    }

    #[test]
    fn a_suggestion_brings_its_place_in_its_own_fields() {
        let brought = serde_json::to_value(PlaceSuggestion {
            name: "Tempe".into(),
            kind: "City".into(),
            context: "Arizona, United States".into(),
            place: FoundPlace {
                city: "Tempe".into(),
                ..FoundPlace::default()
            },
        })
        .unwrap();
        check!(brought["name"] == "Tempe");
        check!(brought["city"] == "Tempe");
        check!(brought["latitude"] == 0.0);
        check!(brought.get("place").is_none());
        check!(brought.get("lookup").is_none());
    }
}
