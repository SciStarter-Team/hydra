//! Where a finder search is centred, from what the visitor gave: a place's
//! name for the location box, and its coordinates to search from, as
//! orrery's `src/finder/location.rs` finds them. A name from the box's
//! autocomplete comes with coordinates; one typed or linked without them is
//! looked up, and coordinates without a name are named.

use std::net::IpAddr;

use common::message::location::{
    GeocodeReverseRequest, GeocodeReverseResponse, LocationInfo, Point,
};

use crate::geocode::{locate, us_states};

/// What the location box says when the visitor's coordinates can't be
/// named.
const UNNAMED: &str = "Your current location";

/// What the IP2Location data behind `location.ip` holds in a field it can't
/// tell.
const UNTOLD: &str = "-";

/// What a visitor's address in the US names the country, as orrery's does
/// (IP2Location calls it "United States of America").
const US_NAME: &str = "United States";

/// A place a search is centred on.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Location {
    /// As the location box shows it.
    pub name: String,

    /// Where it is, when that's known.
    pub point: Option<Point>,
}

impl Location {
    pub fn longitude(&self) -> Option<f64> {
        self.point.map(|point| point.longitude)
    }

    pub fn latitude(&self) -> Option<f64> {
        self.point.map(|point| point.latitude)
    }

    /// Whether the name is a US state, which is searched by the box around
    /// it rather than from a point.
    pub fn is_state(&self) -> bool {
        us_states::named_state(&self.name).is_some()
    }

    /// What's at or near the place, as a phrase: "near Raleigh", "in Ohio".
    pub fn nearness(&self) -> String {
        let name = us_states::without_country(&self.name);
        if self.is_state() {
            format!("in {name}")
        } else if self.name.is_empty() || self.name == UNNAMED {
            "near you".to_owned()
        } else {
            format!("near {name}")
        }
    }

    /// The visitor's surroundings, by where their network address is
    /// (`location.ip`), named as orrery names them (`NamedPlace::addressed`),
    /// as an address names the place: city, state and country in the US
    /// ("Raleigh, NC, United States"), city and country elsewhere ("Beirut,
    /// Lebanon"), since a region outside the US is seldom one anybody would
    /// know by its name here. The country goes unsaid wherever the name is
    /// shown after a US state ([`Location::nearness`]). Nowhere when that
    /// can't be told: the lookup's `(0, 0)`, or an address it places in no
    /// city, whose point stands for its whole country.
    pub fn of_visitor(found: &LocationInfo) -> Location {
        let told = |part: &str| {
            let part = part.trim();
            (!part.is_empty() && part != UNTOLD).then(|| part.to_owned())
        };
        let point = found
            .as_point()
            .filter(|point| (point.latitude, point.longitude) != (0.0, 0.0));
        let (Some(point), Some(city)) = (point, told(&found.city_name)) else {
            return Location::default();
        };

        let in_us = found.country_code.trim().eq_ignore_ascii_case("US");
        let (region, country) = if in_us {
            let region = told(&found.region_name)
                .map(|region| us_states::state_code(&region).map_or(region, str::to_owned));
            (region, Some(US_NAME.to_owned()))
        } else {
            (None, told(&found.country_name))
        };

        let name = [Some(city), region, country]
            .into_iter()
            .flatten()
            .collect::<Vec<_>>()
            .join(", ");

        Location {
            name,
            point: Some(point),
        }
    }
}

/// The place `name`, at `longitude` and `latitude` when the visitor gave
/// them. A US state needs no point; any other name without one is looked up
/// (`user.geocode.forward`), and a place that can't be found leaves the
/// search uncentred.
pub async fn resolve(name: &str, longitude: Option<f64>, latitude: Option<f64>) -> Location {
    let name = name.split_whitespace().collect::<Vec<_>>().join(" ");

    if let (Some(longitude), Some(latitude)) = (longitude, latitude) {
        let point = Point {
            latitude,
            longitude,
        };
        let name = if name.is_empty() {
            named(point).await
        } else {
            name
        };
        return Location {
            name,
            point: Some(point),
        };
    }

    if name.is_empty() || us_states::named_state(&name).is_some() {
        return Location { name, point: None };
    }

    let point = locate(&[&name]).await;
    Location { name, point }
}

/// The visitor's surroundings, by their network address
/// ([`Location::of_visitor`]).
pub async fn visitor(address: Option<IpAddr>) -> Location {
    let Some(address) = address else {
        return Location::default();
    };
    match common::service::request::<LocationInfo>("location.ip", address.to_string()).await {
        Ok(found) => Location::of_visitor(&found),
        Err(err) => {
            tracing::warn!("The finder couldn't tell where {address} is: {err}");
            Location::default()
        }
    }
}

/// What to call the place at `point`: its city, region and country, each
/// the geocoder knows.
async fn named(point: Point) -> String {
    let found: Result<GeocodeReverseResponse, _> = common::service::request(
        "user.geocode.reverse",
        GeocodeReverseRequest {
            latitude: point.latitude,
            longitude: point.longitude,
        },
    )
    .await;

    let name = found
        .map(|found| {
            [found.city, found.state, found.country]
                .into_iter()
                .map(|part| part.trim().to_owned())
                .filter(|part| !part.is_empty())
                .collect::<Vec<_>>()
                .join(", ")
        })
        .unwrap_or_default();

    if name.is_empty() {
        UNNAMED.to_owned()
    } else {
        name
    }
}

#[cfg(test)]
mod tests {
    use assert2::check;

    use super::*;

    fn found(latitude: &str, longitude: &str, city: &str, region: &str) -> LocationInfo {
        LocationInfo {
            latitude: latitude.into(),
            longitude: longitude.into(),
            city_name: city.into(),
            region_name: region.into(),
            ..LocationInfo::default()
        }
    }

    fn in_country(found: LocationInfo, code: &str, country: &str) -> LocationInfo {
        LocationInfo {
            country_code: code.into(),
            country_name: country.into(),
            ..found
        }
    }

    /// In the US, the city, the state's code and the country, which the
    /// page leaves unsaid after the state; elsewhere, the city and the
    /// country.
    #[test]
    fn a_visitor_is_named_for_their_city_state_and_country() {
        let raleigh = in_country(
            found("35.78", "-78.64", "Raleigh", "North Carolina"),
            "US",
            "United States of America",
        );
        let location = Location::of_visitor(&raleigh);
        check!(location.name == "Raleigh, NC, United States");
        check!(location.nearness() == "near Raleigh, NC");
        check!(location.latitude() == Some(35.78));
        check!(location.longitude() == Some(-78.64));

        let beirut = in_country(
            found("33.89", "35.50", "Beirut", "Beyrouth"),
            "LB",
            "Lebanon",
        );
        let location = Location::of_visitor(&beirut);
        check!(location.name == "Beirut, Lebanon");
        check!(location.nearness() == "near Beirut, Lebanon");
    }

    #[test]
    fn a_visitor_found_nowhere_is_nowhere() {
        check!(Location::of_visitor(&found("0", "0", "", "")) == Location::default());
        check!(Location::of_visitor(&found("", "", "", "")) == Location::default());
    }

    /// IP2Location places some addresses only in a country: its city and
    /// region are "-", and its point is one for the whole country.
    #[test]
    fn a_visitor_found_in_no_city_is_nowhere() {
        check!(Location::of_visitor(&found("40.71", "-74.00", "-", "-")) == Location::default());
        check!(Location::of_visitor(&found("40.71", "-74.00", "", "")) == Location::default());
    }

    #[test]
    fn what_cant_be_told_is_left_out() {
        check!(Location::of_visitor(&found("33.89", "35.50", "Beirut", "-")).name == "Beirut");
        let boston = |region: &str| {
            Location::of_visitor(&in_country(
                found("42.36", "-71.06", "Boston", region),
                "US",
                "-",
            ))
            .name
        };
        check!(boston("-") == "Boston, United States");
        check!(boston(" ") == "Boston, United States");
        check!(boston("Nowhere") == "Boston, Nowhere, United States");
    }

    #[test]
    fn a_place_is_near_or_in_or_where_the_visitor_is() {
        let nearness = |name: &str| {
            Location {
                name: name.into(),
                point: None,
            }
            .nearness()
        };
        check!(nearness("Raleigh, NC") == "near Raleigh, NC");
        check!(nearness("Raleigh, NC, United States") == "near Raleigh, NC");
        check!(nearness("Paris, United States") == "near Paris, United States");
        check!(nearness("Ohio") == "in Ohio");
        check!(nearness("Ohio, United States") == "in Ohio");
        check!(nearness(UNNAMED) == "near you");
        check!(nearness("") == "near you");
    }

    #[tokio::test]
    async fn a_state_needs_no_point() {
        let location = resolve("  New   Jersey ", None, None).await;
        check!(location.name == "New Jersey");
        check!(location.point == None);
        check!(location.is_state());
    }

    #[tokio::test]
    async fn coordinates_given_with_a_name_keep_it() {
        let location = resolve("Home", Some(-78.64), Some(35.78)).await;
        check!(location.name == "Home");
        check!(location.longitude() == Some(-78.64));
    }
}
