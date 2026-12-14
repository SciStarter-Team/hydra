//! A project's answer to "where can you do this?", ready to display.
//!
//! The exchange shows this in three places -- the search card, the project
//! page and the event page -- and all build the value here, so they cannot
//! word the same place differently. Events carry the same location fields
//! as projects, spelled the same way.
//!
//! The wording is shared with orrery, whose `Where` type in `src/common.rs`
//! renders the same field on the same projects. The two are a cross-codebase
//! pair: if the phrasing changes in one it has to change in the other, or the
//! same project reads differently depending on which site is serving it.
//! What is *not* shared is the spelling of `location_type`: orrery stores the
//! codes `ANY`/`NEAR`/`AT`, and its sync translates them into the display
//! strings hydra stores, so each side matches on what it holds.

use crate::event::location::picked_point;

/// The `location_type` of a project doable anywhere.
pub const ANYWHERE: &str = "Global, anywhere on the planet";

/// The `location_type` of a project confined to an area, its `regions`.
pub const IN_A_RANGE: &str = "In a geographic location or range";

/// The `location_type` of a project tied to its address.
pub const AT_AN_ADDRESS: &str = "At a specific address";

/// Where something is joined, as the add forms and orrery's event form ask
/// it: "Is it in person or online?", and for in person, at an address, across
/// an area, or wherever each participant is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LocationMode {
    InPerson,
    Online,
    /// In person, wherever each participant is, as in a worldwide bioblitz:
    /// no address and no region. An event's mode alone, offered only by the
    /// event form's picker.
    Anywhere,
    Region,
}

impl LocationMode {
    pub fn as_str(self) -> &'static str {
        match self {
            LocationMode::InPerson => "in_person",
            LocationMode::Online => "online",
            LocationMode::Anywhere => "anywhere",
            LocationMode::Region => "region",
        }
    }

    /// The mode a form names, as [`LocationMode::as_str`] writes it; `None`
    /// for one it doesn't name.
    pub fn parse(mode: &str) -> Option<Self> {
        [
            LocationMode::InPerson,
            LocationMode::Online,
            LocationMode::Anywhere,
            LocationMode::Region,
        ]
        .into_iter()
        .find(|candidate| candidate.as_str() == mode.trim())
    }

    /// The mode a saved event is in, read from its `location_type` and
    /// whether it's joined only online, as orrery's event form reads it; `None`
    /// for a `location_type` that names no mode.
    pub fn of_event(location_type: &str, entirely_online: bool) -> Option<Self> {
        if entirely_online {
            return Some(LocationMode::Online);
        }
        match location_type {
            AT_AN_ADDRESS => Some(LocationMode::InPerson),
            IN_A_RANGE => Some(LocationMode::Region),
            ANYWHERE => Some(LocationMode::Anywhere),
            _ => None,
        }
    }

    /// Whether an event in this mode is held at an address, and so at a kind
    /// of venue.
    pub fn at_address(self) -> bool {
        self == LocationMode::InPerson
    }

    /// The `location_type` orrery's form gives an event in this mode, as
    /// orrery's sync spells it here: an online event, and one in person
    /// wherever each participant is, are both anywhere.
    pub fn event_location_type(self) -> &'static str {
        match self {
            LocationMode::Online | LocationMode::Anywhere => ANYWHERE,
            LocationMode::InPerson => AT_AN_ADDRESS,
            LocationMode::Region => IN_A_RANGE,
        }
    }
}

/// What a form's location section says of the place an event or project is
/// held at.
#[derive(Debug, Clone, Copy)]
pub struct PlaceGiven<'a> {
    pub location_name: &'a str,
    pub address: &'a str,
    pub city: &'a str,
    /// Where the place picked in the place search is, or where it was saved
    /// pinned; blank when none was.
    pub latitude: &'a str,
    pub longitude: &'a str,
    /// What was left typed in the place search, never picked or used.
    pub place_query: &'a str,
}

/// Which form's location section a place is given in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlaceOf {
    Event,
    Project,
}

impl PlaceOf {
    fn noun(self) -> &'static str {
        match self {
            PlaceOf::Event => "event",
            PlaceOf::Project => "project",
        }
    }
}

/// Why an event or project held at one place given neither an address nor
/// a city can't be saved.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MissingPlace {
    /// A venue named (as the words typed in the place search are used, as
    /// orrery's forms use them), or a place picked, still needs its address.
    VenueWithoutAddress,
    /// Words left in the search were never picked or used.
    Unpicked,
    /// Nothing at all was given.
    Nothing,
}

impl MissingPlace {
    /// What to do about it, in the form for what's `of`.
    pub fn message(self, of: PlaceOf) -> String {
        match self {
            MissingPlace::VenueWithoutAddress => {
                "Add the venue\u{2019}s city or street address.".to_string()
            }
            MissingPlace::Unpicked => {
                "Choose a place from the list, or use what you typed as the venue name.".to_string()
            }
            MissingPlace::Nothing => format!(
                "Enter the address or city where the {} takes place.",
                of.noun()
            ),
        }
    }

    /// Whether the address fields themselves, the street and the city, are
    /// what's to be filled in, and so are marked with the problem and shown:
    /// for a venue named or a place picked without them, as orrery's place
    /// check marks them.
    pub fn marks_address_fields(self) -> bool {
        self == MissingPlace::VenueWithoutAddress
    }
}

/// Why an event or project held at one place, as `place` gives it, can't be
/// saved, or `None` when it has an address or a city.
pub fn missing_place(place: PlaceGiven) -> Option<MissingPlace> {
    if !place.address.trim().is_empty() || !place.city.trim().is_empty() {
        return None;
    }
    let picked = picked_point(place.latitude, place.longitude).is_some();
    Some(if !place.location_name.trim().is_empty() || picked {
        MissingPlace::VenueWithoutAddress
    } else if !place.place_query.trim().is_empty() {
        MissingPlace::Unpicked
    } else {
        MissingPlace::Nothing
    })
}

/// A project's location fields as stored, which its page and its finder
/// card read the same way ([`StoredLocation::read`]).
#[derive(Debug, Clone, Copy)]
pub struct StoredLocation<'a> {
    pub location_type: &'a str,
    pub landuse: &'a str,
    pub regions_description: &'a str,
    pub location_description: &'a str,
    pub city: &'a str,
    pub state: &'a str,
    pub country: &'a str,
    pub address: &'a str,

    /// Its regions as GeoJSON, when it has any.
    pub regions: Option<&'a str>,
}

impl StoredLocation<'_> {
    /// Where the project is, as a reader should see it, and its area as
    /// GeoJSON when that has a map to draw. An area is named by its regions
    /// description, else its location description, as orrery's `Where::new`
    /// names it.
    pub fn read(self) -> (Where, Option<String>) {
        let area_description = [self.regions_description, self.location_description]
            .into_iter()
            .map(str::trim)
            .find(|text| !text.is_empty())
            .unwrap_or_default();
        let location = Where::new(
            self.location_type,
            self.landuse,
            area_description,
            self.regions.is_some(),
            self.city,
            self.state,
            self.country,
            self.address,
        );
        let coverage = self
            .regions
            .filter(|_| location.has_map())
            .map(str::to_owned);
        (location, coverage)
    }
}

/// A project's location, as a reader should see it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum Where {
    /// The project says nothing about where it happens.
    #[default]
    Unstated,

    Online,

    /// Doable anywhere. `landuse` names the kind of place the project asks
    /// people to visit, and is empty when the project didn't say.
    Anywhere {
        landuse: String,
    },

    /// Confined to an area. `coverage` is true when a polygon exists to draw.
    Area {
        coverage: bool,
        description: String,
    },

    /// Tied to one address.
    At {
        address: String,
    },
}

impl Where {
    /// Build the display from a project's raw location fields.
    ///
    /// `location_type` carries the display strings orrery's sync sends, and
    /// anything unrecognised -- including the empty string a project that
    /// never answered arrives with -- says nothing rather than guessing.
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        location_type: &str,
        landuse: &str,
        description: &str,
        coverage: bool,
        city: &str,
        state: &str,
        country: &str,
        address: &str,
    ) -> Where {
        match location_type {
            ANYWHERE => Where::Anywhere {
                landuse: landuse.trim().to_owned(),
            },
            IN_A_RANGE => Where::Area {
                coverage,
                description: description.trim().to_owned(),
            },
            AT_AN_ADDRESS => Where::At {
                address: Where::address_line(city, state, country, address),
            },
            _ => Where::Unstated,
        }
    }

    /// City and state together when both are known, else the most specific
    /// single field the project filled in.
    fn address_line(city: &str, state: &str, country: &str, address: &str) -> String {
        let (city, state) = (city.trim(), state.trim());

        if !city.is_empty() && !state.is_empty() {
            return format!("{city}, {state}");
        }

        [city, state, country.trim(), address.trim()]
            .into_iter()
            .find(|part| !part.is_empty())
            .unwrap_or_default()
            .to_owned()
    }

    /// The wording shown to a reader.
    ///
    /// Empty means there is nothing to say and the caller omits the row.
    pub fn label(&self) -> &str {
        match self {
            Where::Unstated => "",
            Where::Online => crate::event::detail::Place::VIRTUAL,
            Where::Anywhere { landuse } if !landuse.is_empty() => landuse,
            Where::Anywhere { .. } => "Global, anywhere on the planet",
            Where::Area { description, .. } if !description.is_empty() => description,
            Where::Area { .. } => "In an area or range",
            Where::At { address } if !address.is_empty() => address,
            Where::At { .. } => "At a specific address",
        }
    }

    /// Whether a coverage polygon exists to offer as a map.
    pub fn has_map(&self) -> bool {
        matches!(self, Where::Area { coverage: true, .. })
    }
}

#[cfg(test)]
mod tests {
    use super::Where;

    fn location(location_type: &str) -> Where {
        Where::new(location_type, "", "", false, "", "", "", "")
    }

    #[test]
    fn unknown_location_types_say_nothing() {
        // The empty string is real data: projects that never answered arrive
        // from orrery's sync with it.
        assert_eq!(location("").label(), "");
        assert_eq!(location("somewhere new").label(), "");
        // The orrery-side spellings are not hydra's, and must not half-match.
        assert_eq!(location("ANY").label(), "");
        assert_eq!(location("NEAR").label(), "");
    }

    #[test]
    fn online_projects_say_virtual() {
        assert_eq!(Where::Online.label(), "Virtual");
    }

    #[test]
    fn anywhere_prefers_the_landuse_the_project_gave() {
        let stated = Where::new(
            "Global, anywhere on the planet",
            "rivers and streams",
            "",
            false,
            "",
            "",
            "",
            "",
        );
        assert_eq!(stated.label(), "rivers and streams");

        assert_eq!(
            location("Global, anywhere on the planet").label(),
            "Global, anywhere on the planet"
        );
    }

    #[test]
    fn an_area_prefers_its_description_over_the_generic_phrase() {
        let described = Where::new(
            "In a geographic location or range",
            "",
            "Murraylands catchments",
            true,
            "",
            "",
            "",
            "",
        );
        assert_eq!(described.label(), "Murraylands catchments");

        assert_eq!(
            location("In a geographic location or range").label(),
            "In an area or range"
        );
    }

    #[test]
    fn only_an_area_with_a_polygon_offers_a_map() {
        let area = |coverage| {
            Where::new(
                "In a geographic location or range",
                "",
                "",
                coverage,
                "",
                "",
                "",
                "",
            )
        };

        assert!(area(true).has_map());
        assert!(!area(false).has_map());

        // A polygon left behind on a project that has since gone global is
        // not a map.
        let global = Where::new(
            "Global, anywhere on the planet",
            "",
            "",
            true,
            "",
            "",
            "",
            "",
        );
        assert!(!global.has_map());
    }

    #[test]
    fn an_address_pairs_city_with_state_and_otherwise_takes_what_it_has() {
        let at = |city, state, country, address| {
            Where::new(
                "At a specific address",
                "",
                "",
                false,
                city,
                state,
                country,
                address,
            )
        };

        assert_eq!(
            at("Adelaide", "SA", "Australia", "1 North Tce").label(),
            "Adelaide, SA"
        );
        assert_eq!(
            at("Adelaide", "", "Australia", "1 North Tce").label(),
            "Adelaide"
        );
        assert_eq!(at("", "", "Australia", "1 North Tce").label(), "Australia");
        assert_eq!(at("", "", "", "1 North Tce").label(), "1 North Tce");
        assert_eq!(at("", "", "", "").label(), "At a specific address");
    }

    #[test]
    fn whitespace_only_fields_count_as_absent() {
        let padded = Where::new(
            "At a specific address",
            "",
            "",
            false,
            "  ",
            " ",
            "Australia",
            "",
        );
        assert_eq!(padded.label(), "Australia");

        let landuse = Where::new(
            "Global, anywhere on the planet",
            "   ",
            "",
            false,
            "",
            "",
            "",
            "",
        );
        assert_eq!(landuse.label(), "Global, anywhere on the planet");
    }
}
