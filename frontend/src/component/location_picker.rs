//! The location section of the add forms, which the event page's location
//! editor shows too: "Is it in person or virtual?" (for an event, "How will
//! people attend?"), a place search, the address, the region editor, the
//! location note and, for a project, its link. An event's webpage is asked
//! with its registration link instead.

use crate::{
    choice::{ChoiceList, ChoiceRadios, ChoiceValue},
    component::floating_field::FormErrors,
};

/// The answers to an event's "Where does it take place?", asked once it is
/// in person: the location mode each chooses, its words, and the note under
/// them.
pub const PLACE_ANSWERS: [(&str, &str, &str); 3] = [
    (
        "in_person",
        "At one place",
        "A venue, park, or other address people come to",
    ),
    (
        "region",
        "Across an area",
        "Such as a city, park system, or watershed, drawn on a map",
    ),
    (
        "anywhere",
        "Anywhere in the world",
        "Wherever each person is, as in a worldwide bird count",
    ),
];

/// What the fields of a place's address show while they're empty: one
/// place, made up, field by field, as the place search asks them
/// ([`PlaceSearch`]).
pub const PLACE_NAME_HINT: &str = "e.g., Riverside Nature Center";
pub const STREET_HINT: &str = "e.g., 123 Main Street";
pub const CITY_HINT: &str = "e.g., Philadelphia";
pub const STATE_HINT: &str = "e.g., Pennsylvania";
pub const ZIP_HINT: &str = "e.g., 19103";
pub const COUNTRY_HINT: &str = "e.g., United States";

/// The area editor: a MapLibre map the area is drawn on, a search that adds
/// civil regions to it by name (`crate::add::regions`), and the hidden field
/// that sends what's drawn. `js/region-editor.js` (loaded by
/// `Head::with_region_editor`) does the drawing. Drop this into any form
/// that asks for a `regions` geometry, with [`RegionHelp`] under its
/// problems.
#[derive(sailfish::TemplateOnce)]
#[template(path = "site/region_editor.stpl.html")]
pub struct RegionEditor {
    /// Form field name the geometry is submitted under.
    field_name: String,
    /// DOM id of the hidden input (the map editor's `data-target`).
    field_id: String,
    /// Existing geometry as a GeoJSON string (empty for a fresh editor).
    initial: String,
    /// The id of the element giving guidance about the area.
    description_id: Option<&'static str>,
    /// The id of the message telling the area's problem, when it has one.
    problem: Option<String>,
}

impl RegionEditor {
    /// An editor submitting the area drawn as `field_name`, from the hidden
    /// input `field_id`, starting from `initial` (GeoJSON; empty for none).
    pub fn new(
        field_name: impl Into<String>,
        field_id: impl Into<String>,
        initial: impl Into<String>,
    ) -> Self {
        RegionEditor {
            field_name: field_name.into(),
            field_id: field_id.into(),
            initial: initial.into(),
            description_id: None,
            problem: None,
        }
    }

    /// The id of the element giving guidance about the area, which assistive
    /// software reads with it.
    pub fn described_by(mut self, id: &'static str) -> Self {
        self.description_id = Some(id);
        self
    }

    /// Mark the area invalid when one of `errors` is about it.
    pub fn errors(mut self, errors: &FormErrors) -> Self {
        self.problem = errors.described_by(&self.field_name);
        self
    }

    /// The ids `aria-describedby` lists: its problem's message when it has
    /// one, then its guidance.
    fn description_ids(&self) -> String {
        self.problem
            .as_deref()
            .into_iter()
            .chain(self.description_id)
            .collect::<Vec<_>>()
            .join(" ")
    }
}

/// How to draw an area on the map, under a [`RegionEditor`]'s problems.
#[derive(sailfish::TemplateOnce, Default)]
#[template(path = "site/region_help.stpl.html")]
pub struct RegionHelp;

/// The location section: an "in person or virtual?" mode select, a place
/// type-ahead search backed by `/add/place-search` with the structured address
/// fields behind a details disclosure, the region editor (revealed on request),
/// a free-text location note, and a project's link. Backed by
/// `js/location-picker.js`.
#[derive(sailfish::TemplateOnce)]
#[template(path = "site/location_picker.stpl.html")]
pub struct LocationPicker {
    mode: String,
    place: PlaceFields,
    location_description: String,
    /// The project's link; an event's webpage isn't asked here.
    url: String,
    region_editor: RegionEditor,
    /// Whether this is an event's location: where in person is asked
    /// (`PLACE_ANSWERS`), with the mode only an event has (anywhere in the
    /// world), a virtual event is asked no location note, and no link is
    /// asked.
    for_event: bool,
    /// The kind of venue an event held at an address is held at, one answer
    /// or none, asked under the location note.
    venues: Option<ChoiceRadios>,
    /// What's wrong with the form, when it was refused; marks the controls
    /// it is about.
    errors: FormErrors,
}

impl LocationPicker {
    /// Build from the common location fields shared by both forms.
    pub fn build(
        mode: &str,
        location_name: &str,
        address: &str,
        city: &str,
        state: &str,
        zip: &str,
        country: &str,
        latitude: &str,
        longitude: &str,
        location_description: &str,
        url: &str,
        regions_geojson: &str,
    ) -> Self {
        LocationPicker {
            mode: mode.to_string(),
            place: PlaceFields {
                location_name: location_name.to_string(),
                address: address.to_string(),
                city: city.to_string(),
                state: state.to_string(),
                zip: zip.to_string(),
                country: country.to_string(),
                latitude: latitude.to_string(),
                longitude: longitude.to_string(),
                place_query: String::new(),
            },
            location_description: location_description.to_string(),
            url: url.to_string(),
            region_editor: RegionEditor::new("regions", "regions-geojson", regions_geojson),
            for_event: false,
            venues: None,
            errors: FormErrors::new(),
        }
    }

    /// Show `query` in the place search, as it was left typed there.
    pub fn with_place_query(mut self, query: &str) -> Self {
        self.place.place_query = query.to_string();
        self
    }

    /// Ask what an event's location is: ask where an in-person one takes
    /// place, offering the mode only an event has, ask no location note of a
    /// virtual one, and ask no link.
    pub fn for_events(mut self) -> Self {
        self.for_event = true;
        self
    }

    /// Ask which of the kinds of venue `venues` an event held at an address
    /// is held at, if any, with `picked` (a slug, empty for none) chosen,
    /// when there are any.
    pub fn with_venues(mut self, venues: Vec<ChoiceValue>, picked: &str) -> Self {
        self.venues = (!venues.is_empty()).then(|| {
            ChoiceRadios::new(
                "venue",
                crate::event::choice_legend(ChoiceList::EventVenue),
                venues,
                crate::event::location::answered_venue(picked),
            )
        });
        self
    }

    /// Mark the controls `errors` are about, those that are this section's.
    pub fn errors(mut self, errors: &FormErrors) -> Self {
        self.errors = errors.clone();
        self
    }

    /// The place search, for an event, or a project, at one place.
    fn place_search(&self) -> PlaceSearch {
        let label = match self.for_event {
            true => "Event location",
            false => "Project location",
        };
        PlaceSearch::new(label, self.place.clone(), &self.errors)
    }
}

/// A place as a form's place search and the details under it hold it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PlaceFields {
    pub location_name: String,
    pub address: String,
    pub city: String,
    pub state: String,
    pub zip: String,
    pub country: String,

    /// Where a place picked is, or a place saved was pinned; blank for an
    /// address typed, which the save looks up.
    pub latitude: String,
    pub longitude: String,

    /// What was left typed in the place search, kept when the form is
    /// refused so it can still be picked or used.
    pub place_query: String,
}

/// The place search, as the event form asks for an event at one place and
/// the project form for a project: a type-ahead search backed by
/// `/add/place-search`, with the places near the visitor, and the place's
/// name and address behind a disclosure. Backed by `js/location-picker.js`.
#[derive(sailfish::TemplateOnce)]
#[template(path = "site/place_search.stpl.html")]
pub struct PlaceSearch {
    /// What the search is labelled.
    label: &'static str,
    place: PlaceFields,

    /// What's wrong with the form, when it was refused; marks the controls
    /// it is about.
    errors: FormErrors,
}

impl PlaceSearch {
    pub fn new(label: &'static str, place: PlaceFields, errors: &FormErrors) -> Self {
        PlaceSearch {
            label,
            place,
            errors: errors.clone(),
        }
    }
}
