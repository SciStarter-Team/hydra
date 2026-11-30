//! Where places are: addresses looked up through user-service's geocoder
//! (`user.geocode.forward`), and the points derived from them for projects
//! and events.

pub mod us_states;

use anyhow::Error;
use common::{
    message::location::{GeocodeForwardRequest, GeocodeForwardResponse, GeocodeWithin, Point},
    shared::db,
};
use ulid::Ulid;

use crate::{
    event::field::{EventField, EventFieldValue},
    peering::LoadStorePeered,
    project::{
        field::{ProjectField, ProjectFieldValue},
        field_source::FieldSource,
    },
};

/// Geocode address components to a GeoJSON point string.
pub async fn geocode_address_to_point(city: &str, state: &str, country: &str) -> Option<String> {
    geocode_parts(&[city, state, country]).await
}

/// Geocode however many address components are to hand, in the order they
/// would be written on an envelope.
///
/// Empty components are dropped, so a caller can pass a fixed set of fields
/// without first working out which of them were filled in, and callers with
/// more to offer than a city and a state — a street address and a postal code,
/// say — can pass those too.
pub async fn geocode_parts(parts: &[&str]) -> Option<String> {
    Some(locate(parts).await?.to_string())
}

/// Where the address made of `parts` is, taking them as [`geocode_parts`]
/// does.
pub async fn locate(parts: &[&str]) -> Option<Point> {
    locate_within(parts, None).await
}

/// Where the address made of `parts` is, found `within` the country and state
/// it names, if any, taking the parts as [`geocode_parts`] does.
async fn locate_within(parts: &[&str], within: Option<&GeocodeWithin>) -> Option<Point> {
    let parts: Vec<&str> = parts
        .iter()
        .copied()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect();

    if parts.is_empty() {
        return None;
    }

    let request = GeocodeForwardRequest {
        query: parts.join(", "),
        within: within.cloned(),
    };
    let response: GeocodeForwardResponse =
        common::service::request("user.geocode.forward", request)
            .await
            .ok()?;

    Some(Point {
        latitude: response.latitude,
        longitude: response.longitude,
    })
}

/// Where a place is, as a GeoJSON point, as orrery's `geoquery_place` finds
/// it: by its whole address, or, when that finds nowhere (a street the
/// geocoder doesn't know), by its locality, as [`address_tries`] lists them.
/// A place in the United States is looked for there alone, and not taken
/// from outside the state it names ([`search_area`]). A locality is close
/// enough for what a point is for: the place's time zone, and how near it is
/// to a visitor.
pub async fn geocode_address(
    address: &str,
    city: &str,
    state: &str,
    zip: &str,
    country: &str,
) -> Option<String> {
    let (country, within) = search_area(state, country);
    for parts in address_tries(address, city, state, zip, country) {
        if let Some(point) = locate_within(&parts, within.as_ref()).await {
            return Some(point.to_string());
        }
    }
    None
}

/// Where a place with the typed `state` and `country` is looked for: the
/// country to name in the query, and the area the place must be found in.
///
/// A place in the United States, however its country is spelled
/// ([`us_states::names_united_states`]), or left out with a US state, is
/// looked for in the US alone, which says the country better than its typed
/// name does: worldwide, "Unites States" is found in Japan. It must be found
/// in the state it names, when that is a state, so that a mistyped zip
/// ("Waddell, AZ 98355", in Washington) falls through to the city. Anywhere
/// else, it is looked for anywhere in the world.
fn search_area<'a>(state: &str, country: &'a str) -> (&'a str, Option<GeocodeWithin>) {
    let state = us_states::state_code(state);
    let in_us =
        us_states::names_united_states(country) || (country.trim().is_empty() && state.is_some());
    if in_us {
        let within = GeocodeWithin {
            country: "us".to_string(),
            state: state.map(str::to_string),
        };
        ("", Some(within))
    } else {
        (country, None)
    }
}

/// What [`geocode_address`] looks for, in turn: the whole address; then its
/// city, state, zip and country; then without the zip, which is sometimes
/// mistyped; then the zip and country alone. Empty parts are left out, and a
/// try that is the same as an earlier one is not made again. Every try names
/// a city or a zip, since a place known by no more than its state or country
/// is too vague to place.
fn address_tries<'a>(
    address: &'a str,
    city: &'a str,
    state: &'a str,
    zip: &'a str,
    country: &'a str,
) -> Vec<Vec<&'a str>> {
    let (city, zip) = (city.trim(), zip.trim());
    let mut tries: Vec<Vec<&str>> = Vec::new();
    for parts in [
        vec![address, city, state, zip, country],
        vec![city, state, zip, country],
        vec![city, state, country],
        vec![zip, country],
    ] {
        let parts: Vec<&str> = parts
            .into_iter()
            .map(str::trim)
            .filter(|part| !part.is_empty())
            .collect();
        let local = parts
            .iter()
            .any(|part| (!city.is_empty() && *part == city) || (!zip.is_empty() && *part == zip));
        if local && !tries.contains(&parts) {
            tries.push(parts);
        }
    }
    tries
}

/// Place the project at its address as it is saved, or leave it with no
/// point when the address finds nowhere, so an edited address never keeps
/// the point of the one it replaced. Done by whatever changed the address,
/// once it is stored, so that the project's peers are given the point
/// rather than each looking for it. The point is stored from `source`, as
/// the address was.
pub async fn repin_project(project_id: Ulid, source: Option<FieldSource>) -> Result<(), Error> {
    let saved = SavedProjectAddress::of(project_id).await?;
    store_project_point(project_id, saved.located().await, source).await
}

/// Place the project at its address as it is saved, as [`repin_project`]
/// does, when it is saved with an address and no point. Done by whatever
/// makes or imports a project, once it is stored; a project copied from
/// orrery keeps orrery's point, or its lack of one.
pub async fn place_project(project_id: Ulid, source: Option<FieldSource>) -> Result<(), Error> {
    let saved = SavedProjectAddress::of(project_id).await?;
    if saved.pinned || !saved.is_given() {
        return Ok(());
    }
    store_project_point(project_id, saved.located().await, source).await
}

/// A project's address as it is saved, and whether it is pinned.
struct SavedProjectAddress {
    pinned: bool,
    address: String,
    city: String,
    state: String,
    zip: String,
    country: String,
}

impl SavedProjectAddress {
    async fn of(project_id: Ulid) -> Result<Self, Error> {
        let project_id = project_id.to_string();
        Ok(sqlx::query_as!(
            SavedProjectAddress,
            r#"SELECT point IS NOT NULL AS "pinned!: bool", address, city, state, zip, country
               FROM projects WHERE project_id = ?"#,
            project_id
        )
        .fetch_one(db())
        .await?)
    }

    fn is_given(&self) -> bool {
        [
            &self.address,
            &self.city,
            &self.state,
            &self.zip,
            &self.country,
        ]
        .iter()
        .any(|part| !part.trim().is_empty())
    }

    async fn located(&self) -> Option<String> {
        geocode_address(
            &self.address,
            &self.city,
            &self.state,
            &self.zip,
            &self.country,
        )
        .await
    }
}

async fn store_project_point(
    project_id: Ulid,
    point: Option<String>,
    source: Option<FieldSource>,
) -> Result<(), Error> {
    let point = ProjectFieldValue::Point(point);
    match source {
        Some(source) => ProjectField::with_source(project_id, point, source),
        None => ProjectField::new(project_id, point),
    }
    .store()
    .await
}

/// Place the event at its address as it is saved, as [`repin_project`] does
/// a project.
pub async fn repin_event(event_id: Ulid) -> Result<(), Error> {
    let event_id_str = event_id.to_string();
    let row = sqlx::query!(
        r#"SELECT address, city, state, zip, country FROM events WHERE event_id = ?"#,
        event_id_str
    )
    .fetch_one(db())
    .await?;

    let point = geocode_address(&row.address, &row.city, &row.state, &row.zip, &row.country).await;
    EventField::new(event_id, EventFieldValue::Point(point))
        .store()
        .await
}

#[cfg(test)]
mod tests {
    use assert2::check;

    use super::*;

    #[test]
    fn an_address_is_looked_for_whole_and_then_by_its_locality() {
        check!(
            address_tries("12 Elm St", "Ithaca", "NY", "14850", "US")
                == [
                    vec!["12 Elm St", "Ithaca", "NY", "14850", "US"],
                    vec!["Ithaca", "NY", "14850", "US"],
                    vec!["Ithaca", "NY", "US"],
                    vec!["14850", "US"],
                ]
        );
    }

    #[test]
    fn a_place_in_the_united_states_is_looked_for_there_alone() {
        let us = |state: Option<&str>| {
            Some(GeocodeWithin {
                country: "us".to_string(),
                state: state.map(str::to_string),
            })
        };
        check!(search_area("AZ", "USA") == ("", us(Some("AZ"))));
        check!(search_area("New Jersey", "Unites States") == ("", us(Some("NJ"))));
        check!(search_area("MI", "") == ("", us(Some("MI"))));
        check!(search_area("CA, OR, WA", "U.S.A.") == ("", us(None)));
        check!(search_area("Ontario", "Canada") == ("Canada", None));
        // Georgia, the country, is not Georgia, the state.
        check!(search_area("", "Georgia") == ("Georgia", None));
        check!(search_area("", "") == ("", None));
    }

    #[test]
    fn a_try_made_already_is_not_made_again() {
        check!(address_tries("", "Ithaca", "NY", "", "US") == [vec!["Ithaca", "NY", "US"]]);
    }

    #[test]
    fn every_try_names_a_city_or_a_zip() {
        // Without a city, a state and country are too vague.
        check!(
            address_tries("12 Elm St", "", "NY", "14850", "US")
                == [
                    vec!["12 Elm St", "NY", "14850", "US"],
                    vec!["NY", "14850", "US"],
                    vec!["14850", "US"],
                ]
        );
        // Without a zip, a country alone is.
        check!(
            address_tries("12 Elm St", "Ithaca", "NY", "", "US")
                == [
                    vec!["12 Elm St", "Ithaca", "NY", "US"],
                    vec!["Ithaca", "NY", "US"]
                ]
        );
        check!(address_tries("12 Elm St", "", "NY", "", "US").is_empty());
    }
}
