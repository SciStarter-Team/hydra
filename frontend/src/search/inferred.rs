//! Filters read from the words of a search, as orrery reads them
//! (`src/finder/inferred.rs` there). Someone types "outdoor projects for
//! kids about butterflies near Raleigh" into the Project Finder and presses
//! Find; a language model reads it as the finder's own filters (Outdoors;
//! Ages 6–9 and 10–12; near Raleigh) and the words left to search for
//! ("butterflies") ([`ask`]). The search runs with them, each filter a chip
//! like any other, and says what it read, with a link to search the words
//! exactly as typed instead ([`FinderQuery::as_typed`]). What it reads that
//! finds nothing gives way to the words as typed.
//!
//! The words are read only when the form is sent (`infer`): the finder
//! then sends the visitor on to the search it read, whose address says
//! what was read from the words (`typed`, and an `inferred` value for each
//! filter), so it reloads, pages, sorts and loses a chip without reading
//! them again. The form carries the same, and the words the search read
//! (`read_as`): sent again with those words, it isn't read again; sent with
//! new words, what the old ones supplied goes, and the new are read
//! ([`to_read`]).
//!
//! What's read is the finder's filters for who, where and how: subjects
//! stay words, which find a subject better than the topic lists do
//! (Daniel, Dec 18 2026).

mod ask;

use std::net::IpAddr;

use super::{
    location::Location,
    query::{Filter, FinderQuery},
};
use crate::{
    audience::AgeBands,
    choice::{ChoiceList, ChoiceLists, ChoiceValue},
    geocode::us_states,
    llm::spending::Asker,
};

pub use ask::Reading;

/// What a search has that was read from its words, rather than chosen.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Inferred {
    /// The words as the visitor typed them, which the rest was read from.
    pub typed: String,

    pub filters: Vec<Filter>,

    /// Age bands, by slug.
    pub audience: Vec<String>,

    /// US states, by postal code: what a region named comes to.
    pub states: Vec<&'static str>,

    /// The place the search is near, when that was read from the words:
    /// what the search calls it. A place the visitor gives instead, in the
    /// form's location box, is theirs.
    pub place: Option<String>,

    /// Whether leaving out events was read from the words.
    pub events_left_out: bool,

    /// Whether leaving out projects was.
    pub projects_left_out: bool,
}

/// How an address names a filter read from the words, among its
/// `inferred` values.
const FILTER_PREFIX: &str = "filters-";

/// How an address names an age band read from the words: by slug, or, as
/// orrery's addresses name it, by orrery's id.
const AUDIENCE_PREFIX: &str = "audience-";

/// How an address names a US state read from the words, before its
/// postal code.
const STATE_PREFIX: &str = "state-";

/// How an address names the place read from the words, before its name.
/// Older addresses' bare `location` names no place, so marks none as read.
const PLACE_PREFIX: &str = "location-";

const EVENTS_LEFT_OUT: &str = "events";
const PROJECTS_LEFT_OUT: &str = "projects";

impl Inferred {
    /// What an address says was read from the words: the words as typed
    /// (`typed`), and an `inferred` value for each thing read, an age band
    /// read against `lists`. Without the words, nothing was.
    pub fn from_params<'v>(
        typed: &str,
        values: impl IntoIterator<Item = &'v str>,
        lists: &ChoiceLists,
    ) -> Option<Inferred> {
        let typed = typed.trim();
        if typed.is_empty() {
            return None;
        }
        let mut inferred = Inferred {
            typed: typed.to_owned(),
            ..Inferred::default()
        };
        for value in values {
            let value = value.trim();
            if let Some(code) = value.strip_prefix(FILTER_PREFIX) {
                if let Some(filter) = code.parse().ok().and_then(Filter::from_code)
                    && !inferred.filters.contains(&filter)
                {
                    inferred.filters.push(filter);
                }
            } else if let Some(band) = value.strip_prefix(AUDIENCE_PREFIX) {
                if let Some(band) = ChoiceValue::addressed(lists.get(ChoiceList::Audience), band)
                    && !inferred.audience.contains(&band.slug)
                {
                    inferred.audience.push(band.slug.clone());
                }
            } else if let Some(state) = value.strip_prefix(STATE_PREFIX) {
                if let Some(state) = us_states::state_code(state)
                    && !inferred.states.contains(&state)
                {
                    inferred.states.push(state);
                }
            } else if let Some(name) = value.strip_prefix(PLACE_PREFIX) {
                inferred.place = Some(name.to_owned());
            } else {
                match value {
                    EVENTS_LEFT_OUT => inferred.events_left_out = true,
                    PROJECTS_LEFT_OUT => inferred.projects_left_out = true,
                    _ => {}
                }
            }
        }
        Some(inferred)
    }

    /// Only what `query` still has of it: what the visitor has since taken
    /// away wasn't read, as far as the search goes.
    pub fn kept(&self, query: &FinderQuery) -> Inferred {
        Inferred {
            typed: self.typed.clone(),
            filters: self
                .filters
                .iter()
                .copied()
                .filter(|filter| query.filters.contains(filter))
                .collect(),
            audience: self
                .audience
                .iter()
                .filter(|slug| query.audience.contains(slug))
                .cloned()
                .collect(),
            states: self
                .states
                .iter()
                .copied()
                .filter(|state| query.states.contains(state))
                .collect(),
            place: self
                .place
                .clone()
                .filter(|name| !name.is_empty() && *name == query.location),
            events_left_out: self.events_left_out && !query.events,
            projects_left_out: self.projects_left_out && !query.projects,
        }
    }

    /// The address's values for it, of what `query` still has.
    pub fn params(&self, query: &FinderQuery) -> Vec<(&'static str, String)> {
        let kept = self.kept(query);
        let mut params = vec![("typed", kept.typed.clone())];
        let mut value = |value: String| params.push(("inferred", value));
        for filter in &kept.filters {
            value(format!("{FILTER_PREFIX}{}", filter.code()));
        }
        for slug in &kept.audience {
            value(format!("{AUDIENCE_PREFIX}{slug}"));
        }
        for state in &kept.states {
            value(format!("{STATE_PREFIX}{state}"));
        }
        if let Some(name) = &kept.place {
            value(format!("{PLACE_PREFIX}{name}"));
        }
        for (read, name) in [
            (kept.events_left_out, EVENTS_LEFT_OUT),
            (kept.projects_left_out, PROJECTS_LEFT_OUT),
        ] {
            if read {
                value(name.to_owned());
            }
        }
        params
    }

    /// Whether anything at all was read.
    fn is_anything(&self) -> bool {
        !self.filters.is_empty()
            || !self.audience.is_empty()
            || !self.states.is_empty()
            || self.place.is_some()
            || self.events_left_out
            || self.projects_left_out
    }
}

impl FinderQuery {
    /// The search with what was read from its words taken out again, and
    /// the words as typed: what the visitor asked for themselves.
    pub fn as_typed(&self) -> FinderQuery {
        let Some(inferred) = &self.inferred else {
            return self.clone();
        };
        let mut query = self.without_what_was_read();
        query.phrase = inferred.typed.clone();
        if self.sort_meant() == self.usual_sort() {
            query.sort = query.usual_sort();
        }
        query
    }

    /// The search with what was read from its words taken out again, its
    /// words as they are.
    fn without_what_was_read(&self) -> FinderQuery {
        let Some(inferred) = &self.inferred else {
            return self.clone();
        };
        let mut query = self.clone();
        query.inferred = None;
        query
            .filters
            .retain(|filter| !inferred.filters.contains(filter));
        query
            .audience
            .retain(|slug| !inferred.audience.contains(slug));
        query
            .states
            .retain(|state| !inferred.states.contains(state));
        if inferred.place.is_some() {
            query.location.clear();
            query.longitude = None;
            query.latitude = None;
        }
        query.events |= inferred.events_left_out;
        query.projects |= inferred.projects_left_out;
        query
    }
}

/// What the form sent, as it's to be read: as it is, when its words are
/// those of the search read before (`read_as`), whose reading it carries;
/// otherwise its new words, without what the words it had before supplied.
/// The visitor's own choices stay either way.
pub fn to_read(query: FinderQuery, read_as: &str) -> ToRead {
    if query.inferred.is_some() && query.phrase.trim() == read_as.trim() {
        ToRead::AsItIs(query)
    } else {
        ToRead::Words(query.without_what_was_read())
    }
}

/// What to do with what the form sent.
#[derive(Debug)]
pub enum ToRead {
    /// Nothing new to read: search it as it is.
    AsItIs(FinderQuery),

    /// Read its words.
    Words(FinderQuery),
}

/// The search the form sent, with what its words ask for read from them,
/// for `asker` at the address `visitor` ([`to_read`]); or as it was, when
/// there's nothing new to read, nothing more in it than its words, or no
/// reading to be had. `read_as` is the words of the search read before,
/// which the form carries.
pub async fn read(
    asker: &Asker,
    visitor: Option<IpAddr>,
    query: FinderQuery,
    read_as: &str,
) -> FinderQuery {
    let query = match to_read(query, read_as) {
        ToRead::AsItIs(query) => return query,
        ToRead::Words(query) => query,
    };
    if !query.has_phrase() {
        return query;
    }
    let Some(reading) = ask::read(asker, &query.phrase).await else {
        return query;
    };
    let bands = match AgeBands::load().await {
        Ok(bands) => bands,
        Err(err) => {
            tracing::warn!(%err, "Finder filters not read: no age bands");
            return query;
        }
    };
    let place = reading.place(visitor, &query).await;
    applied(&reading, query, &bands, place)
}

/// `query` with `reading` applied, the place it names being `place`, as
/// found: what the visitor asked for themselves stays, and anything read
/// that would undo it is left out.
pub fn applied(
    reading: &Reading,
    query: FinderQuery,
    bands: &AgeBands,
    place: Option<Location>,
) -> FinderQuery {
    let mut read = query.clone();
    let mut inferred = Inferred {
        typed: query.phrase.trim().to_owned(),
        ..Inferred::default()
    };

    for slug in reading.ages(bands) {
        if !read.audience.contains(&slug) {
            read.audience.push(slug.clone());
            inferred.audience.push(slug);
        }
    }

    // Where in the world is one choice of the form's: one the visitor made
    // stands. States say it already, and are the United States.
    let chose_where = read.has(Filter::WithinUsa) || read.has(Filter::OutsideUsa);
    if !read.has(Filter::OutsideUsa) {
        for &state in &reading.states {
            if !read.states.contains(&state) {
                read.states.push(state);
                inferred.states.push(state);
            }
        }
    }
    for &filter in &reading.filters {
        let where_filter = matches!(filter, Filter::WithinUsa | Filter::OutsideUsa);
        if read.has(filter) || (where_filter && (chose_where || !read.states.is_empty())) {
            continue;
        }
        read.filters.push(filter);
        inferred.filters.push(filter);
    }

    if let Some(place) = place.filter(|_| read.location.is_empty()) {
        read.location = place.name.clone();
        read.longitude = place.longitude();
        read.latitude = place.latitude();
        inferred.place = Some(place.name);
    }

    if read.events && read.projects {
        match reading.what {
            ask::What::Events => {
                read.projects = false;
                inferred.projects_left_out = true;
            }
            ask::What::Projects => {
                read.events = false;
                inferred.events_left_out = true;
            }
            ask::What::Both => {}
        }
    }

    if !inferred.is_anything() {
        return query;
    }

    let usual = query.sort_meant() == query.usual_sort();
    read.phrase = reading.keywords.clone();
    if usual {
        read.sort = read.usual_sort();
    }
    read.inferred = Some(inferred);
    read
}

#[cfg(test)]
mod tests;
