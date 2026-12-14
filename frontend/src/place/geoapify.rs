//! Geoapify's geocoder, behind the location picker's place search: the
//! places matching what a person types, and the places around a point.
//! Orrery's forms ask the same of it (orrery src/geo/geoapify.rs). Geoapify
//! serves open data (OpenStreetMap, OpenAddresses, GeoNames), and its terms
//! let what it finds be kept, given the credit [`CREDIT`] gives.
//!
//! Every request carries the site's Geoapify key (`GEOAPIFY_KEY`) and costs
//! a credit of the plan's daily allowance: a search, a full search when the
//! type-ahead one finds nothing, a reverse lookup, or each twenty venues
//! found around a point.

use std::{sync::LazyLock, time::Duration};

use anyhow::{Error, anyhow};
use serde_json::Value;

use super::{FoundPlace, PlaceSuggestion};

const SERVICE: &str = "https://api.geoapify.com";

/// The credit under the places found, as Geoapify's terms ask on its free
/// plan: Geoapify itself, and the open data its places come from. Orrery's
/// forms show the same words (orrery `geo::PLACE_CREDIT`).
pub const CREDIT: &str = r#"Powered by <a href="https://www.geoapify.com/" target="_blank" rel="noopener">Geoapify</a> · © <a href="https://www.openstreetmap.org/copyright" target="_blank" rel="noopener">OpenStreetMap</a> contributors, <a href="https://openaddresses.io/" target="_blank" rel="noopener">OpenAddresses</a>, <a href="https://www.geonames.org/" target="_blank" rel="noopener">GeoNames</a>"#;

/// The kinds of place an event is held at, as Geoapify's place categories
/// name them, for the venues around a person. Leaves out what nobody holds
/// an event at (shops, offices, parking) and what a place has many of
/// (picnic tables, statues, plaques), which would crowd the venues out.
const VENUE_CATEGORIES: &[&str] = &[
    "education",
    "entertainment",
    "leisure.park",
    "national_park",
    "natural",
    "beach",
    "camping",
    "activity.community_center",
    "activity.events_venue",
    "religion.place_of_worship",
    "tourism.information.office",
    "tourism.information.ranger_station",
    "building.public_and_civil",
    "commercial.books",
    "commercial.marketplace",
    "sport.stadium",
    "sport.sports_centre",
    "accommodation.hotel",
];

/// The site's Geoapify key.
const KEY: &str = env!("GEOAPIFY_KEY");

/// How far around a person their venues are looked for, in meters.
const NEARBY: f64 = 1000.0;

/// The words for the kinds of place whose category, read as is, says
/// something else ("commercial.books" would be "Books").
const KIND_WORDS: &[(&str, &str)] = &[
    ("commercial.books", "Bookstore"),
    ("commercial.marketplace", "Market"),
    ("entertainment.culture", "Arts venue"),
    ("building.public_and_civil", "Public building"),
];

/// The words for kinds of place whose particulars aren't kinds of place
/// ("religion.place_of_worship.islam" would be "Islam", "parking.cars"
/// "Cars"): each covers its category and those under it.
const KIND_FAMILIES: &[(&str, &str)] = &[("religion", "Place of worship"), ("parking", "Parking")];

/// The places matching what a person has typed so far, best first, nearest
/// `near` (a longitude and latitude) ranked higher. The type-ahead search
/// misses a whole, punctuated street address ("690 South Novus Place,
/// Tempe") that the full search finds, so when it finds nothing, the full
/// search is asked.
pub(super) async fn suggest(
    text: &str,
    near: Option<(f64, f64)>,
) -> Result<Vec<PlaceSuggestion>, Error> {
    let bias = near.map(|(longitude, latitude)| format!("proximity:{longitude},{latitude}"));
    let mut params = vec![("text", text), ("format", "json"), ("limit", "8")];
    if let Some(bias) = &bias {
        params.push(("bias", bias));
    }

    let found = results(&request("v1/geocode/autocomplete", &params).await?);
    if !found.is_empty() {
        return Ok(found);
    }
    Ok(results(&request("v1/geocode/search", &params).await?))
}

/// The venues within [`NEARBY`] of a point, nearest first.
pub(super) async fn venues_near(
    longitude: f64,
    latitude: f64,
) -> Result<Vec<PlaceSuggestion>, Error> {
    let categories = VENUE_CATEGORIES.join(",");
    let filter = format!("circle:{longitude},{latitude},{NEARBY}");
    let bias = format!("proximity:{longitude},{latitude}");
    let answer = request(
        "v2/places",
        &[
            ("categories", &categories),
            ("conditions", "named"),
            ("filter", &filter),
            ("bias", &bias),
            ("limit", "20"),
        ],
    )
    .await?;

    Ok(venues_within(&answer, NEARBY))
}

/// The street address at a point, if one is within [`NEARBY`] of it.
pub(super) async fn address_at(
    longitude: f64,
    latitude: f64,
) -> Result<Option<PlaceSuggestion>, Error> {
    let latitude_text = latitude.to_string();
    let longitude_text = longitude.to_string();
    let answer = request(
        "v1/geocode/reverse",
        &[
            ("lat", &latitude_text),
            ("lon", &longitude_text),
            ("format", "json"),
        ],
    )
    .await?;

    Ok(address_within(&answer, NEARBY))
}

/// The HTTP client every request here uses: none waits on the geocoder for
/// more than ten seconds, so a slow one fails the lookup rather than holding
/// up the form that asked.
fn client() -> &'static reqwest::Client {
    static CLIENT: LazyLock<reqwest::Client> = LazyLock::new(|| {
        reqwest::Client::builder()
            .timeout(Duration::from_secs(10))
            .user_agent("SciStarter/1.0 (+https://scistarter.org)")
            .build()
            .expect("the geocoder's HTTP client builds")
    });
    &CLIENT
}

/// What Geoapify's `path` answers `params` with. A failure is answered with
/// a failing status and a word on why, which the error carries.
async fn request(path: &str, params: &[(&str, &str)]) -> Result<Value, Error> {
    let response = client()
        .get(format!("{SERVICE}/{path}"))
        .query(params)
        .query(&[("apiKey", KEY)])
        .send()
        .await?;

    let status = response.status();
    if !status.is_success() {
        let why = response.text().await.unwrap_or_default();
        return Err(anyhow!("Geoapify {path} answered {status}: {why}"));
    }
    Ok(response.json().await?)
}

/// The places in a geocoder's answer (`format=json`), best first.
fn results(answer: &Value) -> Vec<PlaceSuggestion> {
    // Whether what was searched for reads as a street address.
    let addressed = answer["query"]["parsed"]["expected_type"] == "building";
    answer["results"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|result| {
            let categories = result["category"]
                .as_str()
                .unwrap_or("")
                .split(';')
                .filter(|c| !c.is_empty())
                .collect();
            // A place found inside the street address searched for (a shop
            // at it) stands for the address: it's what the person typed.
            // (Inside a neighborhood searched for, it's itself.)
            let at_address = addressed && result["rank"]["match_type"] == "inner_part";
            place(result, categories, at_address)
        })
        .collect()
}

/// The venues in a places answer (GeoJSON) no farther than `meters` from
/// where they were looked for around, nearest first.
fn venues_within(answer: &Value, meters: f64) -> Vec<PlaceSuggestion> {
    let mut venues: Vec<(f64, PlaceSuggestion)> = answer["features"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|feature| {
            let properties = &feature["properties"];
            let distance = properties["distance"].as_f64()?;
            // Of its categories (which mix in conditions, "wheelchair.yes"),
            // those it was found by.
            let categories = properties["categories"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .filter(|c| VENUE_CATEGORIES.iter().any(|venue| within(c, venue)))
                .collect();
            (distance <= meters)
                .then(|| place(properties, categories, false))
                .flatten()
                .map(|venue| (distance, venue))
        })
        .collect();
    venues.sort_by(|a, b| a.0.total_cmp(&b.0));
    venues.into_iter().map(|(_, venue)| venue).collect()
}

/// The street address in a reverse lookup's answer, if it's no farther than
/// `meters` from the point (a point out at sea is answered with the ocean,
/// far off).
fn address_within(answer: &Value, meters: f64) -> Option<PlaceSuggestion> {
    let result = answer["results"].as_array()?.first()?;
    if result["distance"].as_f64()? > meters || text(result, "street").is_empty() {
        return None;
    }
    place(result, Vec::new(), true)
}

/// Whether `category` is `parent` or one under it.
fn within(category: &str, parent: &str) -> bool {
    category
        .strip_prefix(parent)
        .is_some_and(|rest| rest.is_empty() || rest.starts_with('.'))
}

/// A field of a result, trimmed, or empty.
fn text<'a>(result: &'a Value, key: &str) -> &'a str {
    result[key].as_str().unwrap_or("").trim()
}

/// One place Geoapify found, from its fields and its `categories`, shown in
/// Geoapify's own two lines (which it words as the place's country does).
/// A venue keeps its name as the venue name; an address (or, `as_address`,
/// a place standing for its address) is offered by its street address; a
/// locality files its name under the part of an address it names. A place
/// with nothing to show can't be told apart from anything, and isn't
/// offered; nor is a locality with no city, bigger than one (a county, a
/// state, a country), which is no one place to go: an address needs its
/// street or its city.
fn place(result: &Value, categories: Vec<&str>, as_address: bool) -> Option<PlaceSuggestion> {
    let longitude = result["lon"].as_f64()?;
    let latitude = result["lat"].as_f64()?;
    // The places API answers venues alone, and doesn't say so.
    let result_type = result["result_type"].as_str().unwrap_or("amenity");
    let as_address = as_address || matches!(result_type, "building" | "street");

    let mut found = FoundPlace {
        timezone: crate::event::zone::name_at(latitude, longitude),
        location_name: String::new(),
        address: street_address(result, result_type),
        city: text(result, "city").to_string(),
        state: text(result, "state").to_string(),
        zip: text(result, "postcode").to_string(),
        country: text(result, "country").to_string(),
        latitude,
        longitude,
    };

    let line1 = text(result, "address_line1");
    let line2 = text(result, "address_line2");
    let (name, kind, context) = if as_address {
        let name = Some(found.address.as_str())
            .filter(|street| !street.is_empty())
            .unwrap_or(line1)
            .to_string();
        // The second line, less the street address it may begin with.
        let context = line2
            .strip_prefix(name.as_str())
            .and_then(|rest| rest.strip_prefix(", "))
            .unwrap_or(line2);
        let kind = if result_type == "street" {
            "Street"
        } else {
            "Address"
        };
        (name, kind.to_string(), context.to_string())
    } else if result_type == "amenity" {
        found.location_name = Some(text(result, "name"))
            .filter(|name| !name.is_empty())
            .unwrap_or(line1)
            .to_string();
        (line1.to_string(), kind_of(&categories), line2.to_string())
    } else {
        if matches!(result_type, "suburb" | "district") {
            // A neighborhood names where in its city the place is, unless
            // it's one of the address's own parts. Its name is the one
            // shown (GeoNames' own can be something else in it).
            let name = line1.split(", ").next().unwrap_or("");
            let named = [&found.city, &found.state, &found.zip, &found.country]
                .iter()
                .any(|part| part.as_str() == name);
            if !name.is_empty() && !named {
                if found.city.is_empty() {
                    found.city = name.to_string();
                } else {
                    found.location_name = name.to_string();
                }
            }
        }
        if found.city.is_empty() {
            return None;
        }
        let kind = match result_type {
            "city" => "City",
            "suburb" | "district" => "Neighborhood",
            "county" => "County",
            "state" => "State",
            "country" => "Country",
            "postcode" => "Postal code",
            _ => "",
        };
        (line1.to_string(), kind.to_string(), line2.to_string())
    };
    if name.is_empty() {
        return None;
    }

    Some(PlaceSuggestion {
        name,
        kind,
        context,
        place: found,
    })
}

/// A place's street address, as its country words one ("4701 West
/// Thunderbird Road", "Hauptstraße 12"), or empty when it has no street.
/// An address's own first line is its street address; a venue's second
/// line begins with it.
fn street_address(result: &Value, result_type: &str) -> String {
    let street = text(result, "street");
    if street.is_empty() {
        return String::new();
    }
    let line = match result_type {
        "building" | "street" => text(result, "address_line1"),
        _ => text(result, "address_line2")
            .split(", ")
            .next()
            .unwrap_or(""),
    };
    if line.contains(street) {
        return line.to_string();
    }
    [text(result, "housenumber"), street]
        .into_iter()
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

/// A short word for what kind of place has `categories` ("University",
/// "Nature reserve"), from the most particular of them; empty when none
/// says.
fn kind_of(categories: &[&str]) -> String {
    let Some(category) = categories
        .iter()
        .copied()
        .max_by_key(|c| c.split('.').count())
    else {
        return String::new();
    };
    let word = KIND_WORDS
        .iter()
        .find(|(c, _)| *c == category)
        .or_else(|| KIND_FAMILIES.iter().find(|(c, _)| within(category, c)));
    if let Some((_, word)) = word {
        return word.to_string();
    }

    let last = category
        .rsplit('.')
        .next()
        .unwrap_or(category)
        .replace('_', " ");
    let mut chars = last.chars();
    chars
        .next()
        .map(|first| first.to_uppercase().chain(chars).collect())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use assert2::check;
    use serde_json::json;

    use super::*;

    fn venue() -> Value {
        json!({
            "name": "Arizona State University West Campus",
            "country": "United States", "state": "Arizona", "city": "Glendale",
            "postcode": "85306", "street": "West Thunderbird Road", "housenumber": "4701",
            "lon": -112.1598483, "lat": 33.6079143,
            "result_type": "amenity",
            "address_line1": "Arizona State University West Campus",
            "address_line2": "4701 West Thunderbird Road, Glendale, AZ 85306, United States of America",
            "category": "education.university",
            "rank": {"confidence": 1, "match_type": "full_match"},
        })
    }

    fn only(answer: Value) -> (PlaceSuggestion, FoundPlace) {
        let mut found = results(&answer);
        check!(found.len() == 1);
        let s = found.remove(0);
        let place = s.place.clone();
        (s, place)
    }

    #[test]
    fn a_venue_keeps_its_name_and_address() {
        let (s, place) = only(json!({"results": [venue()]}));

        check!(s.name == "Arizona State University West Campus");
        check!(s.kind == "University");
        check!(
            s.context == "4701 West Thunderbird Road, Glendale, AZ 85306, United States of America"
        );
        check!(place.location_name == "Arizona State University West Campus");
        check!(place.address == "4701 West Thunderbird Road");
        check!(place.city == "Glendale");
        check!(place.state == "Arizona");
        check!(place.zip == "85306");
        check!(place.country == "United States");
        check!(place.timezone == "America/Phoenix");
    }

    #[test]
    fn a_place_at_the_address_searched_for_is_offered_as_the_address() {
        let (s, place) = only(
            json!({"query": {"parsed": {"expected_type": "building"}}, "results": [{
                "name": "Salt & Straw", "street": "South Novus Place", "housenumber": "690",
                "city": "Tempe", "state": "Arizona", "postcode": "85281", "country": "United States",
                "lon": -111.9281, "lat": 33.4242, "result_type": "amenity",
                "address_line1": "Salt & Straw",
                "address_line2": "690 South Novus Place, Tempe, AZ 85281, United States of America",
                "category": "catering.ice_cream",
                "rank": {"match_type": "inner_part"},
            }]}),
        );

        check!(s.name == "690 South Novus Place");
        check!(s.kind == "Address");
        check!(s.context == "Tempe, AZ 85281, United States of America");
        check!(place.location_name == "");
        check!(place.address == "690 South Novus Place");

        // A place inside a neighborhood searched for is itself.
        let (s, place) = only(
            json!({"query": {"parsed": {"expected_type": "suburb"}}, "results": [{
                "name": "Soho Theatre", "street": "Dean Street", "housenumber": "21",
                "city": "City of Westminster", "state": "England", "country": "United Kingdom",
                "lon": -0.1325, "lat": 51.5139, "result_type": "amenity",
                "address_line1": "Soho Theatre",
                "address_line2": "21 Dean Street, Soho, London, W1D 3NE, United Kingdom",
                "category": "entertainment.culture.theatre",
                "rank": {"match_type": "inner_part"},
            }]}),
        );
        check!(s.name == "Soho Theatre");
        check!(s.kind == "Theatre");
        check!(place.location_name == "Soho Theatre");
        check!(place.address == "21 Dean Street");
    }

    #[test]
    fn an_address_is_offered_by_its_street_address() {
        let (s, place) = only(json!({"results": [{
            "street": "South Novus Place", "housenumber": "690",
            "city": "Tempe", "state": "Arizona", "postcode": "85281", "country": "United States",
            "lon": -111.9281, "lat": 33.4242, "result_type": "building",
            "address_line1": "690 South Novus Place",
            "address_line2": "Tempe, AZ 85281, United States of America",
        }]}));

        check!(s.name == "690 South Novus Place");
        check!(s.kind == "Address");
        check!(s.context == "Tempe, AZ 85281, United States of America");
        check!(place.address == "690 South Novus Place");
        check!(place.location_name == "");
    }

    #[test]
    fn a_street_address_is_worded_as_its_country_words_it() {
        let place = json!({
            "name": "Museum", "street": "Hauptstraße", "housenumber": "12",
            "address_line2": "Hauptstraße 12, 10115 Berlin, Germany",
        });
        check!(street_address(&place, "amenity") == "Hauptstraße 12");

        // Without the street in its line, the parts are put together.
        let place = json!({"street": "Fire Lane", "housenumber": "",
            "address_line2": "Riverhead, NY 11792, United States of America"});
        check!(street_address(&place, "amenity") == "Fire Lane");

        let place = json!({"housenumber": "114;116",
            "address_line2": "114;116, Burlington, MA 01803, United States of America"});
        check!(street_address(&place, "amenity") == "");
    }

    #[test]
    fn a_locality_files_its_name_under_the_part_it_names() {
        let (s, place) = only(json!({"results": [{
            "name": "Tempe", "city": "Tempe", "state": "Arizona", "country": "United States",
            "lon": -111.93, "lat": 33.42, "result_type": "city",
            "address_line1": "Tempe, AZ", "address_line2": "United States of America",
        }]}));
        check!(s.name == "Tempe, AZ");
        check!(s.kind == "City");
        check!(place.city == "Tempe");
        check!(place.location_name == "");

        // A neighborhood in a city names where in it the event is.
        let (s, place) = only(json!({"results": [{
            "name": "Soho", "city": "London", "state": "England", "country": "United Kingdom",
            "lon": -0.1337, "lat": 51.5136, "result_type": "suburb",
            "address_line1": "Soho", "address_line2": "London, ENG, United Kingdom",
        }]}));
        check!(s.kind == "Neighborhood");
        check!(place.location_name == "Soho");
        check!(place.city == "London");

        let (s, place) = only(json!({"results": [{
            "city": "Tempe", "state": "Arizona", "postcode": "85281", "country": "United States",
            "lon": -111.93, "lat": 33.42, "result_type": "postcode",
            "address_line1": "Tempe, AZ 85281", "address_line2": "United States of America",
        }]}));
        check!(s.kind == "Postal code");
        check!(place.zip == "85281");
    }

    #[test]
    fn a_region_bigger_than_a_city_isnt_offered() {
        let beirut = json!({"results": [
            {"name": "Beirut", "city": "Beirut", "state": "Beirut Governorate", "country": "Lebanon",
             "lon": 35.5, "lat": 33.89, "result_type": "city",
             "address_line1": "Beirut", "address_line2": "Beirut, Beirut Governorate, Lebanon"},
            {"name": "Beirut Governorate", "state": "Beirut Governorate", "country": "Lebanon",
             "lon": 35.5, "lat": 33.88, "result_type": "state",
             "address_line1": "Beirut Governorate", "address_line2": "Lebanon"},
            {"name": "Lebanon", "country": "Lebanon", "lon": 35.86, "lat": 33.87,
             "result_type": "country", "address_line1": "Lebanon", "address_line2": ""},
        ]});
        let offered = results(&beirut);
        check!(offered.len() == 1);
        check!(offered[0].kind == "City");
        check!(offered[0].place.city == "Beirut");
    }

    #[test]
    fn a_place_with_nothing_to_show_isnt_offered() {
        let nameless = json!({"results": [{"lon": -111.9, "lat": 33.4, "result_type": "amenity",
            "city": "Tempe"}]});
        check!(results(&nameless).is_empty());
    }

    #[test]
    fn a_kind_is_named_by_the_most_particular_category() {
        check!(
            kind_of(&["leisure.park.nature_reserve", "natural.protected_area"]) == "Nature reserve"
        );
        check!(
            kind_of(&[
                "religion",
                "religion.place_of_worship",
                "religion.place_of_worship.islam"
            ]) == "Place of worship"
        );
        check!(kind_of(&["commercial", "commercial.books"]) == "Bookstore");
        check!(kind_of(&["entertainment.culture"]) == "Arts venue");
        check!(kind_of(&["entertainment.culture.theatre"]) == "Theatre");
        check!(kind_of(&["parking.cars"]) == "Parking");
        check!(kind_of(&[]) == "");
    }

    #[test]
    fn the_venues_around_a_point_are_those_nearby_nearest_first() {
        let venue = |name: &str, distance: f64, categories: Value| {
            json!({"type": "Feature", "properties": {
                "name": name, "city": "Tempe", "lon": -111.93, "lat": 33.42,
                "address_line1": name, "address_line2": "Tempe, AZ 85281, United States of America",
                "categories": categories, "distance": distance,
            }})
        };
        let answer = json!({"type": "FeatureCollection", "features": [
            venue("Mountain America Stadium", 487.0,
                json!(["sport", "sport.stadium", "wheelchair", "wheelchair.limited"])),
            venue("Far Park", 1082.0, json!(["leisure", "leisure.park"])),
            venue("Standing Stones", 76.0, json!(["leisure", "leisure.park"])),
        ]});

        let venues = venues_within(&answer, NEARBY);
        let names: Vec<_> = venues.iter().map(|s| s.name.as_str()).collect();
        check!(names == ["Standing Stones", "Mountain America Stadium"]);
        // A condition isn't a kind of place.
        check!(venues[1].kind == "Stadium");
        check!(venues[1].place.location_name == "Mountain America Stadium");
    }

    #[test]
    fn a_point_far_from_any_address_has_none() {
        let sea = json!({"results": [{"name": "North Atlantic Ocean", "result_type": "unknown",
            "lon": -40.0, "lat": 30.0, "distance": 494911.0, "address_line1": "0"}]});
        check!(address_within(&sea, NEARBY).is_none());

        let near = json!({"results": [{"street": "Hulse Landing Road", "housenumber": "790",
            "city": "Wading River", "state": "New York", "postcode": "11792",
            "lon": -72.8, "lat": 40.96, "distance": 95.5, "result_type": "building",
            "address_line1": "790 Hulse Landing Road",
            "address_line2": "Wading River, NY 11792, United States of America"}]});
        let s = address_within(&near, NEARBY).unwrap();
        check!(s.name == "790 Hulse Landing Road");
        check!(s.kind == "Address");
    }
}
