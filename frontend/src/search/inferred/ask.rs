//! Asking a language model ([`FINDER_FILTERS`]) what a search's words ask
//! for, as orrery asks it (`src/finder/inferred/ask.rs` there). It answers
//! by filling in a form held to the finder's own choices; its words left to
//! search for must be words that were typed. An answer is kept, by the
//! search's words, so the same search is read once.

use std::{
    collections::HashMap,
    net::IpAddr,
    sync::{LazyLock, Mutex},
};

use serde::Deserialize;
use serde_json::json;

use super::super::{
    location::{self, Location},
    query::{Filter, FinderQuery},
    words,
};
use crate::{
    audience::AgeBands,
    geocode::us_states,
    llm::{
        FINDER_FILTERS,
        form::{Form, fill_in},
        spending::Asker,
    },
};

/// What the model is told: orrery's words (`INSTRUCTIONS` in its
/// `src/finder/inferred/ask.rs`), word for word, so that both finders read
/// a search alike. A change to them is made in both.
const INSTRUCTIONS: &str = include_str!("../../../finder-filters.txt");

/// The longest search read, in characters: past that, it's searched as
/// typed.
const LONGEST: usize = 300;

/// How many readings are kept before they're all let go.
const KEPT: usize = 5_000;

/// The answers the form offers for how someone takes part, and the
/// filters they are.
const SETTINGS: [(&str, Filter); 5] = [
    ("from_home", Filter::FromHome),
    ("virtual", Filter::Online),
    ("indoors", Filter::Indoors),
    ("outdoors", Filter::Outdoors),
    ("anywhere_anytime", Filter::AnywhereAnytime),
];

/// For in or outside the United States.
const COUNTRIES: [(&str, Filter); 2] = [
    ("usa", Filter::WithinUsa),
    ("outside_usa", Filter::OutsideUsa),
];

/// For what a project offers.
const FEATURES: [(&str, Filter); 2] = [
    ("classroom_materials", Filter::ClassroomMaterials),
    ("smartphone_app", Filter::MobileApp),
];

/// The answer for none of them.
const NONE: &str = "any";

/// Whether a search is for projects, events, or both.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum What {
    Both,
    Projects,
    Events,
}

/// What a search's words ask for, as the finder's choices.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reading {
    /// The words left to search for, as they were typed.
    pub keywords: String,

    /// The ages asked about, 0 for not said.
    youngest: i64,
    oldest: i64,

    pub filters: Vec<Filter>,

    /// US states a region named takes in, by postal code.
    pub states: Vec<&'static str>,

    /// A place named, as it was typed.
    place: String,

    /// Whether it asks for what's near the searcher.
    near_me: bool,

    pub what: What,
}

impl Reading {
    /// The place it names, as typed.
    #[cfg(test)]
    pub fn place_named(&self) -> &str {
        &self.place
    }

    /// The slugs of the age bands the ages asked about fall in. All of them
    /// is no narrowing at all, so none.
    pub fn ages(&self, bands: &AgeBands) -> Vec<String> {
        if self.youngest <= 0 && self.oldest <= 0 {
            return Vec::new();
        }
        let oldest = (self.oldest > 0).then_some(self.oldest);
        if oldest.is_some_and(|oldest| oldest < self.youngest) {
            return Vec::new();
        }
        let slugs = bands.overlapping(self.youngest.max(0), oldest);
        if slugs.len() == bands.iter().count() {
            return Vec::new();
        }
        slugs
    }

    /// The place it asks to search near, when `query` doesn't name one
    /// already: the place named, when it can be found, as a point or a US
    /// state, or else where the searcher is, by their network address
    /// (`visitor`), when they asked for near them. A place named is what
    /// they meant by near.
    pub async fn place(&self, visitor: Option<IpAddr>, query: &FinderQuery) -> Option<Location> {
        if !query.location.is_empty() {
            return None;
        }
        if self.place.is_empty() {
            if !self.near_me {
                return None;
            }
            let here = location::visitor(visitor).await;
            return here.point.is_some().then_some(here);
        }
        let found = location::resolve(&self.place, None, None).await;
        let in_the_usa = match (found.is_state(), found.point) {
            (true, _) => true,
            (false, Some(point)) => us_states::roughly_in_the_usa(point.longitude, point.latitude),
            (false, None) => return None,
        };
        // A place that isn't where the search is otherwise asked to be is a
        // lookup gone wrong ("the western United States" put in Arabia).
        let wants = |filter| self.filters.contains(&filter) || query.has(filter);
        if (wants(Filter::WithinUsa) && !in_the_usa) || (wants(Filter::OutsideUsa) && in_the_usa) {
            tracing::info!(place = ?self.place, point = ?found.point, "Finder dropped a place read");
            return None;
        }
        Some(found)
    }
}

/// The form's fields, as the model fills them in.
#[derive(Debug, Deserialize)]
struct Answer {
    keywords: String,
    youngest: i64,
    oldest: i64,
    setting: String,
    country: String,
    states: Vec<String>,
    features: Vec<String>,
    place: String,
    near_me: bool,
    what: String,
}

impl Answer {
    /// What it says, of what `typed` could mean.
    fn reading(self, typed: &str) -> Reading {
        let chosen = |table: &[(&str, Filter)], answer: &str| {
            table
                .iter()
                .find(|(name, _)| name.eq_ignore_ascii_case(answer.trim()))
                .map(|(_, filter)| *filter)
        };
        let mut filters: Vec<Filter> = chosen(&SETTINGS, &self.setting)
            .into_iter()
            .chain(chosen(&COUNTRIES, &self.country))
            .collect();
        for feature in &self.features {
            if let Some(filter) = chosen(&FEATURES, feature)
                && !filters.contains(&filter)
            {
                filters.push(filter);
            }
        }

        let what = match self.what.trim().to_ascii_lowercase().as_str() {
            "projects" => What::Projects,
            "events" => What::Events,
            _ => What::Both,
        };

        Reading {
            keywords: typed_words(&self.keywords, typed),
            youngest: self.youngest,
            oldest: self.oldest,
            filters,
            states: self
                .states
                .iter()
                .filter_map(|state| us_states::state_code(state))
                .fold(Vec::new(), |mut states, state| {
                    if !states.contains(&state) {
                        states.push(state);
                    }
                    states
                }),
            place: blank_if_quotes(&self.place),
            near_me: self.near_me,
            what,
        }
    }
}

/// `text`, trimmed, unless it's only quote marks, which the model can
/// write for nothing at all.
fn blank_if_quotes(text: &str) -> String {
    let text = text.trim();
    if text.chars().all(|c| matches!(c, '"' | '\'' | '“' | '”')) {
        String::new()
    } else {
        text.to_owned()
    }
}

/// Of the words in `keywords`, those that were typed, in `typed`: the model
/// may leave words out, but not add any.
fn typed_words(keywords: &str, typed: &str) -> String {
    let typed = words::typed(typed);
    keywords
        .split_whitespace()
        .map(|word| word.trim_matches(|c: char| !c.is_alphanumeric()))
        .filter(|word| {
            let found = words::typed(word);
            !found.is_empty() && found.iter().all(|found| typed.contains(found))
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// The form it fills in.
static FORM: LazyLock<Form> = LazyLock::new(|| {
    fn choices(table: &[(&'static str, Filter)]) -> Vec<&'static str> {
        std::iter::once(NONE)
            .chain(table.iter().map(|(name, _)| *name))
            .collect()
    }
    Form {
        name: "finder_filters",
        description: "The Project Finder's filters, and the words left to search for, as read \
                      from a search.",
        schema: json!({
            "type": "object",
            "additionalProperties": false,
            "required": [
                "keywords", "youngest", "oldest", "setting", "country",
                "states", "features", "place", "near_me", "what"
            ],
            "properties": {
                "keywords": {
                    "type": "string",
                    "description": "The words left to search for, as typed."
                },
                "youngest": {
                    "type": "integer",
                    "description": "The youngest age the search is for; 0 when it doesn't say."
                },
                "oldest": {
                    "type": "integer",
                    "description": "The oldest age the search is for; 0 when it doesn't say or has no upper limit."
                },
                "setting": { "type": "string", "enum": choices(&SETTINGS) },
                "country": { "type": "string", "enum": choices(&COUNTRIES) },
                "states": {
                    "type": "array",
                    "items": {
                        "type": "string",
                        "enum": us_states::STATES.iter().map(|state| state.code).collect::<Vec<_>>()
                    }
                },
                "features": {
                    "type": "array",
                    "items": {
                        "type": "string",
                        "enum": FEATURES.iter().map(|(name, _)| *name).collect::<Vec<_>>()
                    }
                },
                "place": {
                    "type": "string",
                    "description": "A place to take part in, as typed; empty when none."
                },
                "near_me": { "type": "boolean" },
                "what": { "type": "string", "enum": ["both", "projects", "events"] }
            }
        }),
    }
});

/// The readings had, by the words searched.
static KEPT_READINGS: LazyLock<Mutex<HashMap<String, Reading>>> = LazyLock::new(Mutex::default);

/// What the search `typed` asks for, for `asker`: as read before, or as
/// the model reads it now. Nothing when it can't be read.
pub async fn read(asker: &Asker, typed: &str) -> Option<Reading> {
    let typed = typed.trim();
    if typed.chars().count() > LONGEST {
        return None;
    }
    let key = words::typed(typed).join(" ");
    if key.is_empty() {
        return None;
    }
    let kept = || {
        KEPT_READINGS
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    };
    if let Some(reading) = kept().get(&key) {
        return Some(reading.clone());
    }

    let filled = fill_in(&FINDER_FILTERS, asker, INSTRUCTIONS, typed, &FORM).await;
    let reading = match filled.map(serde_json::from_value::<Answer>) {
        Ok(Ok(answer)) => answer.reading(typed),
        Ok(Err(err)) => {
            tracing::warn!(?typed, %err, "Finder filters unreadable");
            return None;
        }
        Err(unanswered) => {
            tracing::info!(?typed, %unanswered, "Finder filters not read");
            return None;
        }
    };
    tracing::info!(?typed, ?reading, "Finder filters read");

    let mut kept = kept();
    if kept.len() >= KEPT {
        kept.clear();
    }
    kept.insert(key, reading.clone());
    Some(reading)
}

/// What the model would answer, to fill in by hand in tests.
#[cfg(test)]
pub fn answered(answer: serde_json::Value, typed: &str) -> Reading {
    serde_json::from_value::<Answer>(answer)
        .expect("a test's answer should fill in the form")
        .reading(typed)
}
