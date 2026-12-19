//! The United States as people type it into an address, as orrery's
//! `projects/us_states.py` reads it: which typed countries name the US, and
//! which typed states are its states.

/// A box of longitude and latitude (WGS84), as SpatiaLite's
/// `BuildMbr(min_lon, min_lat, max_lon, max_lat, 4326)` takes it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BoundingBox {
    pub min_lon: f64,
    pub min_lat: f64,
    pub max_lon: f64,
    pub max_lat: f64,
}

/// A state, or the District of Columbia.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct UsState {
    /// Its postal code, which is its ISO 3166-2 code within the US, and how
    /// a geocoder names it.
    pub code: &'static str,
    pub name: &'static str,

    /// The box around its land, as orrery's `us_states::STATES` draws it.
    pub bbox: BoundingBox,
}

const fn us_state(
    code: &'static str,
    name: &'static str,
    min_lon: f64,
    min_lat: f64,
    max_lon: f64,
    max_lat: f64,
) -> UsState {
    UsState {
        code,
        name,
        bbox: BoundingBox {
            min_lon,
            min_lat,
            max_lon,
            max_lat,
        },
    }
}

/// The states, and the District of Columbia, as orrery's `STATES`. Alaska's
/// and Hawaii's boxes are clipped to their main land, so that neither wraps
/// across the antimeridian.
pub const STATES: [UsState; 51] = [
    us_state("AL", "Alabama", -88.473227, 30.223334, -84.88908, 35.008028),
    us_state(
        "AK",
        "Alaska",
        -179.148909,
        51.214183,
        -129.979511,
        71.365162,
    ),
    us_state(
        "AZ",
        "Arizona",
        -114.81651,
        31.332177,
        -109.045223,
        37.00426,
    ),
    us_state("AR", "Arkansas", -94.617919, 33.004106, -89.644395, 36.4996),
    us_state(
        "CA",
        "California",
        -124.409591,
        32.534156,
        -114.131211,
        42.009518,
    ),
    us_state(
        "CO",
        "Colorado",
        -109.060253,
        36.992426,
        -102.041524,
        41.003444,
    ),
    us_state(
        "CT",
        "Connecticut",
        -73.727775,
        40.980144,
        -71.786994,
        42.050587,
    ),
    us_state(
        "DE", "Delaware", -75.788658, 38.451013, -75.048939, 39.839007,
    ),
    us_state(
        "FL", "Florida", -87.634938, 24.523096, -80.031362, 31.000888,
    ),
    us_state(
        "GA", "Georgia", -85.605165, 30.357851, -80.839729, 35.000659,
    ),
    us_state(
        "HI",
        "Hawaii",
        -160.555771,
        18.865459,
        -154.680567,
        22.235445,
    ),
    us_state(
        "ID",
        "Idaho",
        -117.243027,
        41.988057,
        -111.043564,
        49.001146,
    ),
    us_state(
        "IL", "Illinois", -91.513079, 36.970298, -87.494756, 42.508481,
    ),
    us_state("IN", "Indiana", -88.09776, 37.771742, -84.784579, 41.760592),
    us_state("IA", "Iowa", -96.639704, 40.375501, -90.140061, 43.501196),
    us_state(
        "KS",
        "Kansas",
        -102.051744,
        36.993016,
        -94.588413,
        40.003162,
    ),
    us_state(
        "KY", "Kentucky", -89.571509, 36.497129, -81.964971, 39.147458,
    ),
    us_state(
        "LA",
        "Louisiana",
        -94.043147,
        28.928609,
        -88.817017,
        33.019457,
    ),
    us_state("ME", "Maine", -71.083924, 42.977764, -66.949895, 47.459686),
    us_state(
        "MD", "Maryland", -79.487651, 37.911717, -75.048939, 39.723043,
    ),
    us_state(
        "MA",
        "Massachusetts",
        -73.508142,
        41.237964,
        -69.928393,
        42.886589,
    ),
    us_state("MI", "Michigan", -90.418136, 41.696118, -82.413474, 48.2388),
    us_state(
        "MN",
        "Minnesota",
        -97.239209,
        43.499356,
        -89.491739,
        49.384358,
    ),
    us_state(
        "MS",
        "Mississippi",
        -91.655009,
        30.173943,
        -88.097888,
        34.996052,
    ),
    us_state(
        "MO", "Missouri", -95.774704, 35.995683, -89.098843, 40.61364,
    ),
    us_state(
        "MT",
        "Montana",
        -116.050003,
        44.358221,
        -104.039138,
        49.00139,
    ),
    us_state(
        "NE",
        "Nebraska",
        -104.053514,
        39.999998,
        -95.30829,
        43.001708,
    ),
    us_state(
        "NV",
        "Nevada",
        -120.005746,
        35.001857,
        -114.039648,
        42.002207,
    ),
    us_state(
        "NH",
        "New Hampshire",
        -72.557247,
        42.69699,
        -70.610621,
        45.305476,
    ),
    us_state(
        "NJ",
        "New Jersey",
        -75.559614,
        38.928519,
        -73.893979,
        41.357423,
    ),
    us_state(
        "NM",
        "New Mexico",
        -109.050173,
        31.332301,
        -103.001964,
        37.000232,
    ),
    us_state(
        "NY", "New York", -79.762152, 40.496103, -71.856214, 45.01585,
    ),
    us_state(
        "NC",
        "North Carolina",
        -84.321869,
        33.842316,
        -75.460621,
        36.588117,
    ),
    us_state(
        "ND",
        "North Dakota",
        -104.0489,
        45.935054,
        -96.554507,
        49.000574,
    ),
    us_state("OH", "Ohio", -84.820159, 38.403202, -80.518693, 41.977523),
    us_state(
        "OK",
        "Oklahoma",
        -103.002565,
        33.615833,
        -94.430662,
        37.002206,
    ),
    us_state(
        "OR",
        "Oregon",
        -124.566244,
        41.991794,
        -116.463504,
        46.292035,
    ),
    us_state(
        "PA",
        "Pennsylvania",
        -80.519891,
        39.7198,
        -74.689516,
        42.26986,
    ),
    us_state(
        "RI",
        "Rhode Island",
        -71.862772,
        41.146339,
        -71.12057,
        42.018798,
    ),
    us_state(
        "SC",
        "South Carolina",
        -83.35391,
        32.0346,
        -78.54203,
        35.215402,
    ),
    us_state(
        "SD",
        "South Dakota",
        -104.057698,
        42.479635,
        -96.436589,
        45.94545,
    ),
    us_state(
        "TN",
        "Tennessee",
        -90.310298,
        34.982972,
        -81.6469,
        36.678118,
    ),
    us_state("TX", "Texas", -106.645646, 25.837377, -93.508292, 36.500704),
    us_state("UT", "Utah", -114.052962, 36.997968, -109.041058, 42.001567),
    us_state("VT", "Vermont", -73.43774, 42.726853, -71.464555, 45.016659),
    us_state(
        "VA", "Virginia", -83.675395, 36.540738, -75.242266, 39.466012,
    ),
    us_state(
        "WA",
        "Washington",
        -124.848974,
        45.543541,
        -116.915989,
        49.002494,
    ),
    us_state(
        "WV",
        "West Virginia",
        -82.644739,
        37.201483,
        -77.719519,
        40.638801,
    ),
    us_state(
        "WI",
        "Wisconsin",
        -92.888114,
        42.491983,
        -86.805415,
        47.080621,
    ),
    us_state(
        "WY",
        "Wyoming",
        -111.056888,
        40.994746,
        -104.05216,
        45.005904,
    ),
    us_state(
        "DC",
        "District of Columbia",
        -77.119759,
        38.791645,
        -76.909393,
        38.99511,
    ),
];

/// The state `text` is, when it is exactly a state's name or code, ignoring
/// case and spacing; `None` for anything else.
pub fn state(text: &str) -> Option<&'static UsState> {
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    STATES.iter().find(|state| {
        text.eq_ignore_ascii_case(state.code) || text.eq_ignore_ascii_case(state.name)
    })
}

/// Whether the point is in the United States, roughly: in one of the
/// states' bounding boxes, which take in a little of Canada and Mexico
/// along the borders. Enough to tell a place in the country from one far
/// outside it. As orrery's `us_states::roughly_in_the_usa`.
pub fn roughly_in_the_usa(longitude: f64, latitude: f64) -> bool {
    STATES.iter().any(|state| {
        let bbox = &state.bbox;
        (bbox.min_lon..=bbox.max_lon).contains(&longitude)
            && (bbox.min_lat..=bbox.max_lat).contains(&latitude)
    })
}

/// The postal code of the state `text` is, as [`state`] reads it.
pub fn state_code(text: &str) -> Option<&'static str> {
    state(text).map(|state| state.code)
}

/// The state a place's name is when it names a state and nothing narrower,
/// perhaps followed by the country: "Ohio" and "Ohio, United States of
/// America" are Ohio, "Columbus, Ohio" is not. As orrery's
/// `us_states::from_location_text`, which a finder searches a state by.
pub fn named_state(text: &str) -> Option<&'static UsState> {
    let mut parts: Vec<&str> = text
        .split(',')
        .map(str::trim)
        .filter(|part| !part.is_empty())
        .collect();
    if parts.len() > 1 && parts.last().is_some_and(|last| names_united_states(last)) {
        parts.pop();
    }
    match parts.as_slice() {
        [single] => state(single),
        _ => None,
    }
}

/// The location without its country, when that's the United States and what
/// comes before it is a state: "Raleigh, NC" for "Raleigh, NC, United
/// States". Any other location is itself, since its country may be all that
/// says which place is meant. As orrery's `us_states::without_country`.
pub fn without_country(text: &str) -> &str {
    match text.rsplit_once(',') {
        Some((place, country))
            if names_united_states(country)
                && place.rsplit(',').next().and_then(state).is_some() =>
        {
            place.trim()
        }
        _ => text,
    }
}

/// Whether a typed country names the United States, however it's spelled or
/// punctuated: "USA", "U.S. A.", "United States of America", and the
/// misspellings people type ("Unites States", "United States of Amerca").
pub fn names_united_states(text: &str) -> bool {
    let letters: String = text
        .chars()
        .filter(|c| c.is_alphabetic())
        .flat_map(char::to_lowercase)
        .collect();
    matches!(letters.as_str(), "us" | "usa" | "america")
        || (letters.starts_with("unit") && letters.contains("stat"))
}

#[cfg(test)]
mod tests {
    use assert2::check;

    use super::*;

    #[test]
    fn a_point_is_roughly_in_the_usa_or_not() {
        check!(roughly_in_the_usa(-78.64, 35.78)); // Raleigh
        check!(roughly_in_the_usa(-149.9, 61.2)); // Anchorage
        check!(roughly_in_the_usa(-157.86, 21.31)); // Honolulu
        check!(!roughly_in_the_usa(43.24, 25.84)); // Saudi Arabia
        check!(!roughly_in_the_usa(-0.13, 51.51)); // London
    }

    #[test]
    fn a_state_is_known_by_its_name_or_its_code() {
        check!(state_code("AZ") == Some("AZ"));
        check!(state_code(" new   jersey ") == Some("NJ"));
        check!(state_code("dc") == Some("DC"));
        check!(state_code("CA, OR, WA") == None);
        check!(state_code("Ontario") == None);
    }

    #[test]
    fn a_place_naming_only_a_state_is_that_state() {
        check!(named_state("Ohio").map(|state| state.code) == Some("OH"));
        check!(
            named_state("California, United States of America").map(|state| state.code)
                == Some("CA")
        );
        check!(named_state(" ny , USA ").map(|state| state.code) == Some("NY"));
        check!(named_state("Columbus, Ohio") == None);
        check!(named_state("Columbus, Ohio, USA") == None);
        check!(named_state("Atlantis") == None);
        check!(named_state("") == None);
    }

    #[test]
    fn a_country_is_left_out_only_where_the_state_names_the_place() {
        check!(without_country("Raleigh, NC, United States") == "Raleigh, NC");
        check!(
            without_country("Raleigh, North Carolina, United States of America")
                == "Raleigh, North Carolina"
        );
        check!(without_country("California, USA") == "California");
        for whole in [
            "Raleigh, NC",
            "Paris, United States",
            "Victoria, BC, Canada",
            "Tbilisi, Georgia",
            "United States",
            "90210",
            "",
        ] {
            check!(without_country(whole) == whole);
        }
    }

    #[test]
    fn every_box_is_drawn_west_to_east_and_south_to_north() {
        for state in STATES {
            let bbox = state.bbox;
            check!(bbox.min_lon < bbox.max_lon, "{}", state.code);
            check!(bbox.min_lat < bbox.max_lat, "{}", state.code);
            check!((-180.0..=180.0).contains(&bbox.min_lon), "{}", state.code);
        }
    }

    #[test]
    fn the_united_states_however_it_is_typed() {
        for typed in [
            "US",
            "U.S.A.",
            "U.S. A.",
            "usa",
            "United States of America",
            "Unites States",
            "United States of Amerca",
            "America",
        ] {
            check!(names_united_states(typed), "{typed}");
        }
        for typed in ["", "Canada", "United Kingdom", "Australia", "UK"] {
            check!(!names_united_states(typed), "{typed}");
        }
    }
}
