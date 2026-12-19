//! What the finders search for, and the SQL that finds it, as orrery's
//! `src/finder/query.rs` searches: one query of projects and events
//! together, their conditions found kind by kind, ranked by how popular an
//! Affiliate is, how near or local a result is, whether its name holds the
//! words, and then the order asked for.
//!
//! A phrase is read as [`words::read`] reads it, its words finished, and
//! matched in tiers, as orrery's finder matches it: every term as whole
//! words, then at least half of them ([`Tier`]). The tiers that match by
//! the start of a word are for a word still being typed, which a search
//! sent with a button has none of ([`words::Typing`]). Whatever
//! reaches any tier is listed, by its best tier first, in every order: what
//! has every word, then what has some of them. Best match then ranks by how
//! many terms a result has and how rare they are ([`Rank::Relevance`]).
//!
//! Every search that promises what the finder would list runs through here:
//! the Project Finder, the public `/p/finder` API, the concierge, and the
//! home page's list of what's near the visitor, which ranks by the same
//! nearness ([`push_distance`]).

use std::collections::HashMap;
use std::time::Duration;

use anyhow::Error;
use common::{message::user::JoinCountsByProjectsResponse, shared::db, timestring::TimeString};
use sqlx::{QueryBuilder, Row, Sqlite, SqlitePool};

use crate::{
    catalogue::{Catalogue, EVENTS, PROJECTS},
    choice::{ChoiceList, ChoiceLists, OrreryValue, ValueKey, push_picks_any},
    geocode::us_states::{self, UsState},
    lazy_cache::{LazyCached, get_cached, push_cached_value},
    project::{
        ProjectStatus,
        linked_platform::{push_zooniverse_affiliate_filter, zooniverse_affiliates},
        location::ANYWHERE,
        push_listed_project, push_listing_rule,
        where_and_how::When,
    },
};

use super::{
    inferred::Inferred,
    relevance::{self, Judge},
    words::{self, Reading, Typing, fts_string},
};

/// How far away, in kilometres, an online or global project counts as when
/// ranking by nearness: orrery's `project_distance`.
const ONLINE_PROJECT_KM: f64 = 200.0;

/// How far away, in kilometres, an online or global event counts as, and one
/// that can also be joined online counts as at most: orrery's
/// `event_distance`.
const ONLINE_EVENT_KM: f64 = 100.0;

/// How much more a term in a result's name counts towards its relevance than
/// one only in the rest of its text ([`Rank::Relevance`]).
const NAME_WEIGHT: f64 = 10.0;

/// How much farther, in kilometres, an event ranks for every day until its
/// next session.
const EVENT_KM_PER_DAY: f64 = 10.0;

/// How far away something with nothing to measure counts as: farther than
/// anything on Earth, as orrery's `1e12` metres.
const UNMEASURED_KM: f64 = 1e9;

/// The footprint, in square metres, given to a result with no meaningful
/// area in a search of a US state, large enough to sort it after everything
/// geographically specific: orrery's `SENTINEL_AREA`.
const SENTINEL_AREA: f64 = 1e15;

/// The region a project is in when it's in the United States, as orrery's
/// `in_usa!` names it.
const USA_REGION: &str = "United States of America";

/// The sponsor a National Science Foundation project names, as orrery's
/// sponsor choice 162 is called.
const NSF_SPONSOR: &str = "NSF (National Science Foundation)";

/// The finder's filters, by the numbers its addresses and form use.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Filter {
    Online,
    ClassroomMaterials,
    MobileApp,
    Affiliate,
    FederallyFunded,
    WithinUsa,
    OutsideUsa,
    NationalScienceFoundation,
    OnlyOutdoors,
    Zooniverse,

    /// Can be done indoors, and maybe outdoors too.
    Indoors,

    /// Can be done outdoors, and maybe indoors too.
    Outdoors,

    /// Taken part in online or at home.
    FromHome,

    /// With no real barrier to taking part: [`push_anywhere_anytime`].
    AnywhereAnytime,
    AllStatuses,
}

impl Filter {
    pub const ALL: [Filter; 15] = [
        Filter::Online,
        Filter::ClassroomMaterials,
        Filter::MobileApp,
        Filter::Affiliate,
        Filter::FederallyFunded,
        Filter::WithinUsa,
        Filter::OutsideUsa,
        Filter::NationalScienceFoundation,
        Filter::OnlyOutdoors,
        Filter::Zooniverse,
        Filter::Indoors,
        Filter::Outdoors,
        Filter::FromHome,
        Filter::AnywhereAnytime,
        Filter::AllStatuses,
    ];

    /// The filter an address means by this number. Numbers nothing uses are
    /// ignored, so old links keep working.
    pub fn from_code(code: i32) -> Option<Filter> {
        Filter::ALL.into_iter().find(|filter| filter.code() == code)
    }

    /// The number an address gives the filter by.
    pub fn code(self) -> i32 {
        match self {
            Filter::Online => 1,
            Filter::ClassroomMaterials => 2,
            Filter::MobileApp => 3,
            Filter::Affiliate => 4,
            Filter::FederallyFunded => 5,
            Filter::WithinUsa => 6,
            Filter::OutsideUsa => 7,
            Filter::NationalScienceFoundation => 8,
            Filter::OnlyOutdoors => 9,
            Filter::Zooniverse => 10,
            Filter::Indoors => 11,
            Filter::Outdoors => 12,
            Filter::FromHome => 13,
            Filter::AnywhereAnytime => 14,
            Filter::AllStatuses => 99,
        }
    }

    /// Whether only a project can be what the filter asks for, so that a
    /// search asking for it finds no events (Daniel, 2026-11-30).
    pub fn only_projects(self) -> bool {
        match self {
            Filter::ClassroomMaterials
            | Filter::MobileApp
            | Filter::Affiliate
            | Filter::FederallyFunded
            | Filter::NationalScienceFoundation
            | Filter::OnlyOutdoors
            | Filter::Zooniverse
            | Filter::Indoors
            | Filter::Outdoors
            | Filter::FromHome
            | Filter::AnywhereAnytime => true,
            Filter::Online | Filter::WithinUsa | Filter::OutsideUsa | Filter::AllStatuses => false,
        }
    }
}

/// The order a visitor asked for, which applies after any the search itself
/// implies. Orrery reads likes and views as well, which no finder has
/// offered (the Vue finder's were commented out); here they're read as
/// anything else unknown is, as the default.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Sort {
    Created,
    CreatedDescending,
    Updated,
    #[default]
    UpdatedDescending,

    /// Best match: a name that is the phrase itself, then the names the
    /// phrase is in (which every search with a phrase ranks first), then
    /// how many of its terms a result has and how rare they are, then what
    /// more people have joined, then the most recently changed. Without a
    /// phrase to match, it's nearest first where that's a sort
    /// ([`FinderQuery::place_is_a_sort`]) and the search has a place, and
    /// newest first otherwise.
    Phrase,

    /// Nearest first: by distance from the search's point, or, in US
    /// states, the most local first; then what more people have joined,
    /// then the most recently changed. Without a place, it's best match.
    Nearest,
}

impl Sort {
    pub const ALL: [Sort; 6] = [
        Sort::Created,
        Sort::CreatedDescending,
        Sort::Updated,
        Sort::UpdatedDescending,
        Sort::Phrase,
        Sort::Nearest,
    ];

    /// The sort an address names. Anything else means most recently updated.
    pub fn from_param(param: &str) -> Sort {
        Sort::ALL
            .into_iter()
            .find(|sort| sort.param() == param.trim())
            .unwrap_or_default()
    }

    /// How an address names this sort.
    pub fn param(self) -> &'static str {
        match self {
            Sort::Created => "created",
            Sort::CreatedDescending => "-created",
            Sort::Updated => "updated",
            Sort::UpdatedDescending => "-updated",
            Sort::Phrase => "phrase",
            Sort::Nearest => "nearest",
        }
    }
}

/// How far from a search's point what it finds may be, when that's
/// limited: the distances the Project Finder's form offers, as orrery's
/// `query::Within`. Without one, a point only orders what's found.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Within {
    Miles10,
    Miles25,
    Miles50,
    Miles100,
}

impl Within {
    pub const ALL: [Within; 4] = [
        Within::Miles10,
        Within::Miles25,
        Within::Miles50,
        Within::Miles100,
    ];

    pub fn miles(self) -> u32 {
        match self {
            Within::Miles10 => 10,
            Within::Miles25 => 25,
            Within::Miles50 => 50,
            Within::Miles100 => 100,
        }
    }

    /// The distance an address names, by its miles. Anything else is none.
    pub fn from_param(param: &str) -> Option<Within> {
        Within::ALL
            .into_iter()
            .find(|within| within.miles().to_string() == param.trim())
    }

    /// How an address names this distance.
    pub fn param(self) -> String {
        self.miles().to_string()
    }

    /// What the form and the search's chip call it.
    pub fn label(self) -> String {
        format!("Within {} miles", self.miles())
    }

    fn metres(self) -> f64 {
        f64::from(self.miles()) * 1609.344
    }
}

/// Which of what a search's words match it keeps.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Kept {
    /// Everything but what's found only through its description and judged
    /// not about the words ([`FinderQuery::judged`]), by id: everything, when
    /// nothing is.
    AllBut(Vec<String>),

    /// Only what has every term it's found by in its name or summary
    /// ([`push_matched_table`]'s `strong`), which no judge would leave out:
    /// enough to say whether a search finds anything without asking.
    Strong,
}

impl Default for Kept {
    fn default() -> Self {
        Kept::AllBut(Vec::new())
    }
}

/// A list of the Project Finder's form that what's found is counted by:
/// how many results choosing each of its values would add
/// ([`FinderQuery::counts`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Facet {
    Topics,
    Activities,
}

impl Facet {
    pub const ALL: [Facet; 2] = [Facet::Topics, Facet::Activities];

    fn list(self) -> ChoiceList {
        match self {
            Facet::Topics => ChoiceList::Topic,
            Facet::Activities => ChoiceList::Activity,
        }
    }
}

/// One finder search, independent of which page of it is wanted.
#[derive(Clone, Debug, PartialEq)]
pub struct FinderQuery {
    /// What's typed in the search box, read as [`words::terms`] reads it.
    pub phrase: String,

    /// The place searched from, as the location box names it.
    pub location: String,
    pub longitude: Option<f64>,
    pub latitude: Option<f64>,

    /// The values chosen of the lists, by slug.
    pub activity: Vec<String>,
    pub topic: Vec<String>,
    pub audience: Vec<String>,

    /// US states the search is in, by postal code: what's in any one of
    /// them is found ([`FinderQuery::states_in`]).
    pub states: Vec<&'static str>,

    /// How far from the search's point what it finds may be, if that's
    /// limited: only a point limits it ([`FinderQuery::within_point`]).
    pub within: Option<Within>,

    pub filters: Vec<Filter>,
    pub sort: Sort,
    pub tag: String,

    /// A Sustainable Development Goal, as `SDG_13`.
    pub sdg: String,

    pub events: bool,
    pub projects: bool,

    /// Whether to leave out projects that are completed or over.
    pub active: bool,

    /// Whether to keep only what's taken part in somewhere: a project done
    /// in person, an event not held entirely online. The concierge asks for
    /// it; the finder offers no such narrowing, so its addresses don't
    /// carry it ([`FinderQuery::params`]).
    pub in_person: bool,

    /// Whether to leave out the projects that can be done anywhere, anytime
    /// ([`push_anywhere_anytime`]), which the Project Finder lists apart
    /// from what's near a place ([`FinderQuery::anywhere_anytime`]). Its
    /// addresses don't carry it.
    pub leave_out_anywhere_anytime: bool,

    /// Whether nearness is one of the orders a visitor chooses from
    /// ([`Sort::Nearest`]), as on the Project Finder's page, rather than
    /// outranking whichever order is asked for, as it does for the
    /// `/p/finder` JSON, the concierge and the home page. Its addresses
    /// don't carry it.
    pub place_is_a_sort: bool,

    /// What of the search was read from its words, rather than chosen,
    /// and the words as typed ([`Inferred`]).
    pub inferred: Option<Inferred>,

    /// Which of what its words match it keeps ([`Kept`]). Its addresses
    /// don't carry it.
    pub kept: Kept,
}

impl Default for FinderQuery {
    /// The search the Project Finder runs when nothing has been narrowed.
    fn default() -> Self {
        FinderQuery {
            phrase: String::new(),
            location: String::new(),
            longitude: None,
            latitude: None,
            activity: Vec::new(),
            topic: Vec::new(),
            audience: Vec::new(),
            states: Vec::new(),
            within: None,
            filters: Vec::new(),
            sort: Sort::default(),
            tag: String::new(),
            sdg: String::new(),
            events: true,
            projects: true,
            active: true,
            in_person: false,
            leave_out_anywhere_anytime: false,
            place_is_a_sort: false,
            inferred: None,
            kept: Kept::default(),
        }
    }
}

/// Which kind of page a result is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum HitKind {
    Project,
    Event,
}

impl HitKind {
    /// The kind as `entities.kind` holds it.
    fn of_entity(kind: &str) -> Option<HitKind> {
        match kind {
            "Project" => Some(HitKind::Project),
            "Event" => Some(HitKind::Event),
            _ => None,
        }
    }
}

/// A project or event the finder found.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hit {
    pub kind: HitKind,

    /// Its project or event id.
    pub target: String,
    pub slug: String,
    pub name: String,

    /// The best tier it matched the search's phrase by, for a search with
    /// one.
    pub tier: Option<Tier>,
}

impl Hit {
    /// The address of its page.
    pub fn link(&self) -> String {
        match self.kind {
            HitKind::Project => crate::project::detail::path(&self.slug),
            HitKind::Event => crate::event::detail::path(&self.slug),
        }
    }
}

/// One page of a finder search.
#[derive(Debug)]
pub struct FinderPage {
    pub hits: Vec<Hit>,
    pub total: u32,

    /// Counting from 1.
    pub page: u32,

    /// The best tier anything was found by, for a search with a phrase
    /// that found something: what the search log keeps.
    pub tier: Option<Tier>,
}

/// Which ranking terms come first in a search's `ORDER BY`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Rank {
    /// The best tier a result matched the phrase by, before all else: what
    /// has every word comes before what has only some, in every order.
    Tier,
    Popularity,
    Area,
    Distance,

    /// The name that is the phrase, for best match.
    ExactName,

    /// The names the phrase is in.
    Phrase,

    /// How many of the phrase's terms a result has, for best match: what
    /// has more of them first, where it needn't have them all.
    TermsMatched,

    /// How rare the terms a result has are, for best match: what has rarer
    /// ones first, a term in its name counting [`NAME_WEIGHT`] times one only
    /// in the rest of its text. Each term counts once, however often it's
    /// there, so results that have the same terms in the same places tie,
    /// and joins and changes still order them.
    Relevance,
    Requested(Sort),
}

impl Rank {
    /// Whether the rank orders by how many people have joined.
    fn by_joins(self) -> bool {
        matches!(
            self,
            Rank::Popularity | Rank::Requested(Sort::Phrase | Sort::Nearest)
        )
    }
}

/// Where a search is centred, if it is.
#[derive(Clone, Debug, PartialEq)]
pub enum Place {
    /// US states, chosen or named by the location: the boxes around them
    /// narrow the results, and they rank by how local they are.
    States(Vec<&'static UsState>),

    /// A point: the results rank by how near they are.
    Point { longitude: f64, latitude: f64 },
}

/// A coordinate from an address. Zero and anything unreadable mean none,
/// which is what lets `?latitude=&longitude=` and an empty field through.
pub fn coordinate(param: Option<&str>) -> Option<f64> {
    param
        .and_then(|value| value.trim().parse::<f64>().ok())
        .filter(|value| *value != 0.0 && value.is_finite())
}

impl FinderQuery {
    /// The search, as an address that names a retired value means it: the
    /// activity "Exclusively virtual" ([`OrreryValue::EXCLUSIVELY_VIRTUAL`])
    /// is the Virtual filter, as orrery's `FinderQuery::as_meant` reads it.
    pub fn as_meant(mut self, lists: &ChoiceLists) -> FinderQuery {
        let retired = |slug: &String| {
            lists
                .get(ChoiceList::Activity)
                .iter()
                .any(|value| value.slug == *slug && OrreryValue::EXCLUSIVELY_VIRTUAL.is(value))
        };
        if self.activity.iter().any(retired) {
            self.activity.retain(|slug| !retired(slug));
            if !self.filters.contains(&Filter::Online) {
                self.filters.push(Filter::Online);
            }
        }
        self
    }

    /// The search as the Project Finder's address spells it, which reads
    /// back as the same search: what differs from the search the page opens
    /// with, by the names the Vue finder's addresses used.
    pub fn params(&self) -> Vec<(&'static str, String)> {
        let mut params = Vec::new();
        let mut text = |name: &'static str, value: &str| {
            if !value.is_empty() {
                params.push((name, value.to_owned()));
            }
        };
        text("phrase", &self.phrase);
        text("location", &self.location);
        text("tag", &self.tag);
        text("SDG", &self.sdg);

        for (name, value) in [("longitude", self.longitude), ("latitude", self.latitude)] {
            if let Some(value) = value {
                params.push((name, value.to_string()));
            }
        }
        for (name, chosen) in [
            ("activity", &self.activity),
            ("topic", &self.topic),
            ("audience", &self.audience),
        ] {
            params.extend(chosen.iter().map(|slug| (name, slug.clone())));
        }
        params.extend(
            self.states
                .iter()
                .map(|state| ("state", (*state).to_owned())),
        );
        if let Some(within) = self.within {
            params.push(("within", within.param()));
        }
        params.extend(
            self.filters
                .iter()
                .map(|filter| ("filters", filter.code().to_string())),
        );
        for (name, on) in [
            ("events", self.events),
            ("projects", self.projects),
            ("active", self.active),
        ] {
            if !on {
                params.push((name, "false".to_owned()));
            }
        }
        if self.sort_meant() != self.usual_sort() {
            params.push(("ordering", self.sort_meant().param().to_owned()));
        }
        if let Some(inferred) = &self.inferred {
            params.extend(inferred.params(self));
        }
        params
    }

    /// Whether the search box holds any word: punctuation alone is no
    /// search.
    pub fn has_phrase(&self) -> bool {
        !words::typed(&self.phrase).is_empty()
    }

    /// What the phrase asks for, its words finished: a finder's search is
    /// sent with a button.
    pub fn reading(&self) -> Reading {
        words::read(&self.phrase, Typing::Finished)
    }

    /// The order the Project Finder's page lists in when none is asked for:
    /// best match, as it's meant for the search ([`FinderQuery::meant`]).
    pub fn usual_sort(&self) -> Sort {
        self.meant(Sort::Phrase)
    }

    /// The order the results are in: the one asked for, as it's meant for
    /// the search ([`FinderQuery::meant`]).
    pub fn sort_meant(&self) -> Sort {
        self.meant(self.sort)
    }

    /// `sort` as it's meant for the search: best match with no phrase to
    /// match is nearest first, where that's a sort and there's a place, and
    /// otherwise the most recently changed first; nearest first with no
    /// place is best match.
    fn meant(&self, sort: Sort) -> Sort {
        match sort {
            Sort::Phrase if self.has_phrase() => Sort::Phrase,
            Sort::Phrase if self.place_is_a_sort && self.is_placed() => Sort::Nearest,
            Sort::Phrase => Sort::UpdatedDescending,
            Sort::Nearest if !self.is_placed() => self.meant(Sort::Phrase),
            sort => sort,
        }
    }

    pub fn has(&self, filter: Filter) -> bool {
        self.filters.contains(&filter)
    }

    /// Whether the search is centred on a place ([`FinderQuery::place`]).
    pub fn is_placed(&self) -> bool {
        self.place().is_some()
    }

    /// Whether the Project Finder lists what can be done anywhere, anytime
    /// apart ([`FinderQuery::anywhere_anytime`]): near a place, unless that's
    /// all the search asks for.
    pub fn lists_anywhere_apart(&self) -> bool {
        self.is_placed() && !self.has(Filter::AnywhereAnytime)
    }

    /// The projects it would find that can be done anywhere, anytime,
    /// wherever it's centred, and so however far away: the group the
    /// Project Finder lists apart from what's near a place.
    pub fn anywhere_anytime(&self) -> FinderQuery {
        let mut group = FinderQuery {
            location: String::new(),
            longitude: None,
            latitude: None,
            within: None,
            leave_out_anywhere_anytime: false,
            ..self.clone()
        };
        if !group.has(Filter::AnywhereAnytime) {
            group.filters.push(Filter::AnywhereAnytime);
        }
        group
    }

    /// The searches the Project Finder's page makes of it: what it lists,
    /// and near a place, what can be done anywhere, anytime, listed apart
    /// ([`FinderQuery::lists_anywhere_apart`]). The two find nothing in
    /// common.
    pub fn searches(&self) -> Vec<FinderQuery> {
        let grouped = self.lists_anywhere_apart();
        let mut searches = vec![FinderQuery {
            leave_out_anywhere_anytime: grouped,
            ..self.clone()
        }];
        if grouped {
            searches.push(self.anywhere_anytime());
        }
        searches
    }

    /// The search with none of `facet`'s values chosen. A result has any of
    /// those chosen, so this is what's counted to say how many choosing one
    /// more would add ([`FinderQuery::counts`]).
    pub fn without(&self, facet: Facet) -> FinderQuery {
        let mut without = self.clone();
        match facet {
            Facet::Topics => without.topic.clear(),
            Facet::Activities => without.activity.clear(),
        }
        without
    }

    /// Whether any of `facet`'s values are chosen.
    pub fn narrows_by(&self, facet: Facet) -> bool {
        match facet {
            Facet::Topics => !self.topic.is_empty(),
            Facet::Activities => !self.activity.is_empty(),
        }
    }

    /// The search's point and how far from it what it finds may be, when
    /// both are given.
    pub fn within_point(&self) -> Option<(f64, f64, Within)> {
        match (self.place(), self.within) {
            (
                Some(Place::Point {
                    longitude,
                    latitude,
                }),
                Some(within),
            ) => Some((longitude, latitude, within)),
            _ => None,
        }
    }

    /// Whether the search asks for something only a project can be: an
    /// activity, a Sustainable Development Goal, or a filter of
    /// [`Filter::only_projects`]. Such a search finds no events.
    pub fn only_projects(&self) -> bool {
        !self.activity.is_empty()
            || !self.sdg.trim().is_empty()
            || self.filters.iter().any(|filter| filter.only_projects())
    }

    /// The phrase as an FTS5 query for the names it's in: the phrase, or any
    /// phrase taken as it ([`words::phrases_for`]), its last word at the
    /// start of a word. Best match ranks those names first, as it has
    /// always ranked them.
    fn name_phrase(&self) -> String {
        words::either(
            words::phrases_for(&words::spaced(&words::without_apostrophes(&self.phrase)))
                .iter()
                .map(|phrase| phrase_prefix(phrase)),
        )
    }

    /// The US states the search is in: those chosen, and the one the
    /// location names, if it names one, each once.
    pub fn states_in(&self) -> Vec<&'static UsState> {
        let mut states: Vec<&'static UsState> = self
            .states
            .iter()
            .filter_map(|state| us_states::state(state))
            .collect();
        if let Some(state) = us_states::named_state(&self.location)
            && !states.iter().any(|chosen| chosen.code == state.code)
        {
            states.push(state);
        }
        states
    }

    /// Where the search is centred: a point, when the location is one,
    /// which the results rank by distance from (within any states chosen
    /// too); otherwise the states, chosen or named by the location. A point
    /// needs both coordinates.
    pub fn place(&self) -> Option<Place> {
        let located_state = us_states::named_state(&self.location).is_some();
        if !located_state && let (Some(longitude), Some(latitude)) = (self.longitude, self.latitude)
        {
            return Some(Place::Point {
                longitude,
                latitude,
            });
        }

        let states = self.states_in();
        (!states.is_empty()).then_some(Place::States(states))
    }

    /// The ranking terms in order, most significant first. The Affiliate
    /// filter's popularity outranks location, location outranks how well the
    /// name matches the words, and all of them outrank the order asked for.
    /// Where nearness is a sort of its own ([`FinderQuery::place_is_a_sort`]),
    /// location comes first only when it's asked for, breaks best match's
    /// ties, and is no part of any other order.
    fn ranks(&self) -> Vec<Rank> {
        let mut ranks = Vec::new();

        if self.has_phrase() {
            ranks.push(Rank::Tier);
        }

        if self.projects && self.has(Filter::Affiliate) {
            ranks.push(Rank::Popularity);
        }

        let sort = self.sort_meant();
        let location = match self.place() {
            Some(Place::States(_)) => Some(Rank::Area),
            Some(Place::Point { .. }) => Some(Rank::Distance),
            None => None,
        };
        let location_first = !self.place_is_a_sort || sort == Sort::Nearest;

        if location_first {
            ranks.extend(location);
        }

        if sort == Sort::Phrase {
            ranks.push(Rank::ExactName);
        }
        if self.projects && self.has_phrase() {
            ranks.push(Rank::Phrase);
        }
        if sort == Sort::Phrase {
            ranks.push(Rank::TermsMatched);
            ranks.push(Rank::Relevance);
        }

        if !location_first && sort == Sort::Phrase {
            ranks.extend(location);
        }

        ranks.push(Rank::Requested(sort));
        ranks
    }

    /// Whether the order reads how many people have joined each result.
    fn ranks_by_joins(&self) -> bool {
        self.ranks().into_iter().any(Rank::by_joins)
    }

    /// What the conditions and the order read from caches, which a query
    /// can only read once they hold something. The join counts only order
    /// the results: without them, what would rank by them ties, and the
    /// search still answers.
    async fn prepare(&self) -> Result<(), Error> {
        self.prepare_conditions().await?;
        if self.ranks_by_joins()
            && let Err(e) = get_cached(&JoinCounts).await
        {
            tracing::warn!("finder ranking without join counts: {e}");
        }
        Ok(())
    }

    /// What the conditions read from caches, which a query can only read
    /// once they hold something.
    async fn prepare_conditions(&self) -> Result<(), Error> {
        if self.has(Filter::Zooniverse) {
            zooniverse_affiliates().await?;
        }
        Ok(())
    }

    /// The `WITH` before the query: how many have joined each result, when
    /// `joined`, and how each matches the phrase, for a search with one
    /// ([`push_matched_table`]), its terms as rare as `weights` says.
    fn push_with(&self, qb: &mut QueryBuilder<Sqlite>, joined: bool, weights: Option<&Weights>) {
        let reading = self.reading();
        if joined {
            qb.push("WITH ");
            push_joined(qb);
        }
        if !reading.terms.is_empty() {
            qb.push(if joined { ", " } else { "WITH " });
            push_matched_table(qb, &reading, weights);
        }
        qb.push(" ");
    }

    /// The results, and, for a search with a phrase, how each matches it
    /// (`m`), which only what matches the phrase has.
    fn push_from(&self, qb: &mut QueryBuilder<Sqlite>) {
        qb.push(
            " FROM entities e \
             LEFT JOIN projects p ON e.kind = 'Project' AND p.project_id = e.target \
             LEFT JOIN events ev ON e.kind = 'Event' AND ev.event_id = e.target",
        );
        if !self.reading().terms.is_empty() {
            qb.push(" JOIN matched m ON m.id = e.target");
        }
        qb.push(" WHERE e.publish = 1");
    }

    /// The whole condition after `WHERE e.publish = 1`: which projects and
    /// which events may be listed, each found from its own table, and then
    /// the boxes around the states it's in, which apply to both.
    fn push_conditions(&self, qb: &mut QueryBuilder<Sqlite>, now: &TimeString) {
        qb.push(
            " AND ((e.kind = 'Project' AND e.target IN (SELECT p.project_id FROM projects p WHERE ",
        );
        self.push_project_conditions(qb);
        qb.push(
            ")) OR (e.kind = 'Event' AND e.target IN (SELECT ev.event_id FROM events ev WHERE ",
        );
        self.push_event_conditions(qb, now);
        qb.push(")))");

        let states = self.states_in();
        if !states.is_empty() {
            push_state_conditions(qb, &states);
        }

        match &self.kept {
            Kept::AllBut(off_topic) => push_not_off_topic(qb, "e.target", off_topic),
            Kept::Strong if !self.reading().terms.is_empty() => {
                qb.push(" AND m.strong");
            }
            Kept::Strong => {}
        }
    }

    /// A project flagged, marked a duplicate or a test is never listed, nor
    /// is a hidden one: [`push_listed_project`]. "Any status" lists what's
    /// inactive as well, as unchecking "active" does. Orrery's drops the
    /// status condition altogether, which would list hidden projects too,
    /// against the rule both servers document.
    fn push_project_conditions(&self, qb: &mut QueryBuilder<Sqlite>) {
        if !self.projects {
            qb.push("0");
            return;
        }
        qb.push("1");

        push_listed_project(qb, self.active && !self.has(Filter::AllStatuses));

        if !self.tag.is_empty() {
            push_tag_condition(qb, "project_tags", "project_id", "p.project_id", &self.tag);
        }

        if self.in_person {
            qb.push(" AND p.in_person = 1");
        }

        if self.leave_out_anywhere_anytime {
            qb.push(" AND NOT ");
            push_anywhere_anytime(qb);
        }

        if !self.sdg.is_empty() {
            qb.push(
                " AND instr(',' || REPLACE(UPPER(p.sustainable_development_goals), ' ', '') || ',', \
                 ',' || UPPER(",
            );
            qb.push_bind(self.sdg.trim().to_string());
            qb.push(") || ',') > 0");
        }

        if self.within_point().is_some() {
            self.push_within(qb, Located::Project);
        } else if matches!(self.place(), Some(Place::Point { .. })) {
            qb.push(" AND (p.regions IS NOT NULL OR p.point IS NOT NULL OR p.entirely_online = 1 OR p.location_type = ");
            qb.push_bind(ANYWHERE);
            qb.push(")");
        }

        for (list, chosen) in [
            (ChoiceList::Activity, &self.activity),
            (ChoiceList::Topic, &self.topic),
            (ChoiceList::Audience, &self.audience),
        ] {
            push_picks_any(qb, "p.project_id", list, ValueKey::Slug, chosen);
        }

        for filter in &self.filters {
            push_project_filter(qb, *filter);
        }
    }

    /// Upcoming means a session begins from now on, as orrery's
    /// `event_next_session`. A search asking for what only a project can be
    /// ([`FinderQuery::only_projects`]) finds no events. Of the other
    /// filters, "can be done virtually" and the two of where narrow events, and
    /// of the lists topics and ages, which events pick from the projects'
    /// lists; "any status" asks nothing of an event.
    fn push_event_conditions(&self, qb: &mut QueryBuilder<Sqlite>, now: &TimeString) {
        if !self.events || self.only_projects() {
            qb.push("0");
            return;
        }

        qb.push("ev.event_id IN (SELECT event_id FROM event_instances WHERE begin >= ");
        qb.push_bind(now.clone());
        qb.push(")");

        if !self.tag.is_empty() {
            push_tag_condition(qb, "event_tags", "event_id", "ev.event_id", &self.tag);
        }

        if self.in_person {
            qb.push(" AND ev.entirely_online = 0");
        }

        if self.has(Filter::Online) {
            push_online_event_condition(qb);
        }

        for filter in [Filter::WithinUsa, Filter::OutsideUsa] {
            if self.has(filter) {
                push_usa_condition(qb, &EVENTS, filter);
            }
        }

        push_picks_any(
            qb,
            "ev.event_id",
            ChoiceList::Topic,
            ValueKey::Slug,
            &self.topic,
        );
        push_picks_any(
            qb,
            "ev.event_id",
            ChoiceList::Audience,
            ValueKey::Slug,
            &self.audience,
        );

        // Ranking from a point needs somewhere to measure from, or the
        // online distance.
        if self.within_point().is_some() {
            self.push_within(qb, Located::Event);
        } else if matches!(self.place(), Some(Place::Point { .. })) {
            qb.push(
                " AND (ev.regions IS NOT NULL OR ev.point IS NOT NULL \
                 OR ev.entirely_online = 1 OR ev.also_online = 1 OR ev.location_type = ",
            );
            qb.push_bind(ANYWHERE);
            qb.push(")");
        }
    }

    /// Keeps the projects or events `table` reads to what has a place
    /// within the search's distance of its point: its area, when it has one,
    /// or else its point, as orrery's `push_within`. What can be done
    /// anywhere has no place to be near, nor has what has neither area nor
    /// point, which is how what's only online is kept out: hydra has no
    /// "online" location type, as orrery's `ON`. An event held in person
    /// and also online counts by its place. An area too wide to measure on
    /// the ellipsoid ([`measurable_footprint`]) is near only what it covers.
    fn push_within(&self, qb: &mut QueryBuilder<Sqlite>, table: Located) {
        let Some((longitude, latitude, within)) = self.within_point() else {
            return;
        };
        let t = table.alias();
        qb.push(format!(" AND {t}.location_type IS NOT "));
        qb.push_bind(ANYWHERE);
        qb.push(format!(
            " AND COALESCE(CASE WHEN {t}.regions IS NOT NULL THEN \
             CASE WHEN {measurable} THEN ST_Distance({t}.regions, ",
            measurable = measurable_footprint(table),
        ));
        push_search_point(qb, latitude, longitude);
        qb.push(", 1) <= ");
        qb.push_bind(within.metres());
        qb.push(format!(" ELSE ST_Intersects({t}.regions, "));
        push_search_point(qb, latitude, longitude);
        qb.push(format!(") END ELSE ST_Distance({t}.point, "));
        push_search_point(qb, latitude, longitude);
        qb.push(", 1) <= ");
        qb.push_bind(within.metres());
        qb.push(" END, 0) = 1");
    }

    /// The order, `exact_names` what's named exactly the words typed
    /// ([`exact_names`]).
    fn push_order(&self, qb: &mut QueryBuilder<Sqlite>, exact_names: &[String], now: &TimeString) {
        qb.push(" ORDER BY ");

        for rank in self.ranks() {
            match rank {
                Rank::Tier => {
                    qb.push("m.tier, ");
                }
                Rank::Popularity => {
                    push_joins(qb);
                    qb.push(" DESC, ");
                }
                Rank::Area => {
                    if let Some(Place::States(states)) = self.place() {
                        push_area(qb, &states);
                    }
                }
                Rank::Distance => {
                    if let Some(Place::Point {
                        longitude,
                        latitude,
                    }) = self.place()
                    {
                        qb.push("CASE WHEN e.kind = 'Project' THEN ");
                        push_distance(qb, Located::Project, latitude, longitude, now);
                        qb.push(" ELSE ");
                        push_distance(qb, Located::Event, latitude, longitude, now);
                        qb.push(" END, ");
                    }
                }
                Rank::ExactName => {
                    // The name that is the words typed first: a search for
                    // "eBird" finds eBird before the trackers named after
                    // it, and "globe at night" finds "GLOBE at Night!".
                    if !exact_names.is_empty() {
                        qb.push("CASE WHEN e.target IN (");
                        let mut ids = qb.separated(", ");
                        for id in exact_names {
                            ids.push_bind(id.clone());
                        }
                        qb.push(") THEN 1 ELSE 2 END, ");
                    }
                }
                Rank::Phrase => {
                    // Name matches first, wherever a word of the name starts
                    // with the phrase, as orrery ranks "Birdata" among the
                    // names matching "bird".
                    qb.push(
                        "CASE WHEN e.target IN (SELECT entity_id FROM entities_fts \
                         WHERE entities_fts MATCH ",
                    );
                    qb.push_bind(format!("{{title}} : ({})", self.name_phrase()));
                    qb.push(") THEN 1 ELSE 2 END, ");
                }
                Rank::TermsMatched => {
                    qb.push("m.words DESC, ");
                }
                Rank::Relevance => {
                    qb.push("m.relevance DESC, ");
                }
                Rank::Requested(Sort::Phrase | Sort::Nearest) => {
                    // Then what more people have joined, then the newest.
                    push_joins(qb);
                    qb.push(" DESC, ");
                    push_last_change(qb);
                    qb.push(" DESC, ");
                }
                Rank::Requested(Sort::Created) => {
                    qb.push("COALESCE(p.created, ev.created), ");
                }
                Rank::Requested(Sort::CreatedDescending) => {
                    qb.push("COALESCE(p.created, ev.created) DESC, ");
                }
                Rank::Requested(Sort::Updated) => {
                    push_last_change(qb);
                    qb.push(", ");
                }
                Rank::Requested(Sort::UpdatedDescending) => {
                    push_last_change(qb);
                    qb.push(" DESC, ");
                }
            }
        }

        // Without this, results that tie can swap between pages.
        qb.push("e.target");
    }

    /// How many projects and events match, and the best tier any matched
    /// the phrase by, for a search with one that found something.
    async fn count(&self, pool: &SqlitePool) -> Result<(u32, Option<Tier>), Error> {
        let now = TimeString::now();
        let mut qb = QueryBuilder::new("");
        self.push_with(&mut qb, false, None);
        qb.push("SELECT COUNT(*), ");
        qb.push(match self.has_phrase() {
            true => "MIN(m.tier)",
            false => "NULL",
        });
        self.push_from(&mut qb);
        self.push_conditions(&mut qb, &now);
        let (count, best): (i64, Option<i64>) = qb.build_query_as().fetch_one(pool).await?;
        Ok((
            u32::try_from(count).unwrap_or(u32::MAX),
            best.and_then(Tier::of_number),
        ))
    }

    /// The projects and events matching, in the finder's order: `limit` of
    /// them from `offset` on.
    async fn hits(&self, pool: &SqlitePool, limit: u32, offset: u32) -> Result<Vec<Hit>, Error> {
        let now = TimeString::now();
        let ranks = self.ranks();
        let weights = if ranks.contains(&Rank::Relevance) {
            Some(weights(pool, &self.reading()).await?)
        } else {
            None
        };
        let exact_names = if ranks.contains(&Rank::ExactName) {
            exact_names(pool, &self.phrase).await?
        } else {
            Vec::new()
        };
        let mut qb = QueryBuilder::new("");
        self.push_with(&mut qb, self.ranks_by_joins(), weights.as_ref());
        qb.push("SELECT e.kind, e.target, e.slug, COALESCE(p.name, ev.name, ''), ");
        qb.push(match self.has_phrase() {
            true => "m.tier",
            false => "NULL",
        });
        self.push_from(&mut qb);
        self.push_conditions(&mut qb, &now);
        self.push_order(&mut qb, &exact_names, &now);
        qb.push(" LIMIT ");
        qb.push_bind(i64::from(limit));
        qb.push(" OFFSET ");
        qb.push_bind(i64::from(offset));

        let rows: Vec<(String, String, String, String, Option<i64>)> =
            qb.build_query_as().fetch_all(pool).await?;
        Ok(rows
            .into_iter()
            .filter_map(|(kind, target, slug, name, tier)| {
                Some(Hit {
                    kind: HitKind::of_entity(&kind)?,
                    target,
                    slug,
                    name,
                    tier: tier.and_then(Tier::of_number),
                })
            })
            .collect())
    }

    /// The search without what it finds only through descriptions and
    /// `judge` judges isn't about its words ([`relevance`]), so that what's
    /// left out is left out of everything the Project Finder's page shows
    /// of it alike, judged once: what it lists, and what it lists apart as
    /// done anywhere, anytime ([`FinderQuery::searches`]), which carry the
    /// verdicts with them; and, for each of the form's lists a value is
    /// chosen of, the same with none chosen, which the counts of that list
    /// are of ([`FinderQuery::counts`]). What can't be judged is kept.
    pub async fn judged(self, judge: &Judge) -> FinderQuery {
        let now = TimeString::now();
        let shown = self.shown();
        let off_topic =
            relevance::left_out(judge, &self.reading(), |qb| push_any_of(qb, &shown, &now)).await;
        FinderQuery {
            kept: Kept::AllBut(off_topic),
            ..self
        }
    }

    /// Every search the Project Finder's page shows something of: its
    /// [`FinderQuery::searches`], and each of them with no value chosen of
    /// a list it narrows by, which that list's counts are of.
    fn shown(&self) -> Vec<FinderQuery> {
        let searches = self.searches();
        let mut shown = searches.clone();
        for facet in Facet::ALL {
            shown.extend(
                searches
                    .iter()
                    .filter(|search| search.narrows_by(facet))
                    .map(|search| search.without(facet)),
            );
        }
        shown
    }

    /// How many of what the Project Finder's page lists of the search
    /// ([`FinderQuery::searches`]) have each of `facet`'s values, by slug,
    /// when none of them is chosen: how many choosing a value would add,
    /// choices of one list finding what has any of them. An event takes
    /// its topics from the projects' list and has no activities.
    pub async fn counts(&self, facet: Facet) -> Result<HashMap<String, u32>, Error> {
        self.prepare_conditions().await?;
        self.counts_in(db(), facet).await
    }

    /// [`FinderQuery::counts`] in the database `pool`, the caches its
    /// conditions read already read ([`FinderQuery::prepare_conditions`]).
    async fn counts_in(
        &self,
        pool: &SqlitePool,
        facet: Facet,
    ) -> Result<HashMap<String, u32>, Error> {
        let now = TimeString::now();
        let searches: Vec<FinderQuery> = self
            .searches()
            .iter()
            .map(|search| search.without(facet))
            .collect();
        let mut qb = QueryBuilder::new("");
        self.push_with(&mut qb, false, None);
        qb.push(
            "SELECT a.value, COUNT(DISTINCT a.target) FROM choice_assignments a \
             WHERE a.list = ",
        );
        qb.push_bind(facet.list());
        qb.push(" AND a.target IN (SELECT e.target");
        push_any_of(&mut qb, &searches, &now);
        if facet == Facet::Activities {
            qb.push(" AND e.kind = 'Project'");
        }
        qb.push(") GROUP BY a.value");

        let rows: Vec<(String, i64)> = qb.build_query_as().fetch_all(pool).await?;
        Ok(rows
            .into_iter()
            .map(|(slug, count)| (slug, u32::try_from(count).unwrap_or(u32::MAX)))
            .collect())
    }

    /// Whether the Project Finder's page would find anything for the
    /// search in the database `pool` ([`FinderQuery::searches`]), keeping
    /// only what no judge would
    /// leave out ([`Kept::Strong`]), so that it's known without asking.
    pub(super) async fn finds_anything(&self, pool: &SqlitePool) -> Result<bool, Error> {
        let sure = FinderQuery {
            kept: Kept::Strong,
            ..self.clone()
        };
        sure.prepare_conditions().await?;
        let now = TimeString::now();
        let mut qb = QueryBuilder::new("");
        sure.push_with(&mut qb, false, None);
        qb.push("SELECT EXISTS (SELECT 1");
        push_any_of(&mut qb, &sure.searches(), &now);
        qb.push(")");
        Ok(qb.build_query_scalar().fetch_one(pool).await?)
    }

    /// Page `page` of the results, `size` to a page, as the caller pages
    /// them: whatever matches the phrase by any tier, by its best tier
    /// first, so "pollin" still finds the pollinator projects, and a search
    /// none has every word of finds those with most.
    pub async fn page(&self, page: u32, size: u32) -> Result<FinderPage, Error> {
        self.prepare().await?;
        self.page_in(db(), page, size).await
    }

    /// [`FinderQuery::page`] in the database `pool`, reading whatever its
    /// caches hold ([`FinderQuery::prepare`]).
    async fn page_in(&self, pool: &SqlitePool, page: u32, size: u32) -> Result<FinderPage, Error> {
        let page = page.max(1);
        let (total, tier) = self.count(pool).await?;
        let hits = self
            .hits(pool, size, (page - 1).saturating_mul(size))
            .await?;
        Ok(FinderPage {
            hits,
            total,
            page,
            tier,
        })
    }

    /// The `limit` projects and events nearest the point, as the Project
    /// Finder would list them searching from there: the home page's list of
    /// what's near the visitor.
    pub async fn nearest(latitude: f64, longitude: f64, limit: u32) -> Result<Vec<Hit>, Error> {
        FinderQuery {
            latitude: Some(latitude),
            longitude: Some(longitude),
            ..FinderQuery::default()
        }
        .hits(db(), limit, 0)
        .await
    }
}

/// How the phrase has to appear for something to match.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PhraseMatch {
    /// As whole words: "ant" does not find "Antarctica".
    #[default]
    WholeWord,

    /// At the start of a word: "pollin" finds "pollinators".
    Prefix,
}

/// How many of a search's terms a result has, and how: the finders list
/// whatever reaches any tier, by the best it reaches first, as orrery's
/// finder does. Each is best in the order declared.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub enum Tier {
    /// Every term, as whole words.
    #[default]
    All,

    /// Every term, by the start its words share ([`words::prefix`]).
    AllPrefix,

    /// At least half the terms, rounded up, as whole words.
    Most,

    /// At least half the terms, by the start their words share.
    MostPrefix,
}

impl Tier {
    const ORDER: [Tier; 4] = [Tier::All, Tier::AllPrefix, Tier::Most, Tier::MostPrefix];

    /// Whether a result has every term: what the finders list before
    /// [`SOME_OF_YOUR_WORDS`](super::view::SOME_OF_YOUR_WORDS).
    pub fn has_every_term(self) -> bool {
        matches!(self, Tier::All | Tier::AllPrefix)
    }

    /// How many of `terms` terms a result has to have to reach the tiers
    /// that don't need them all: half, rounded up, and at least one.
    fn most(terms: usize) -> usize {
        terms.div_ceil(2).max(1)
    }

    /// What SQL calls it: its place in [`Tier::ORDER`], counting from 1.
    fn number(self) -> i64 {
        match self {
            Tier::All => 1,
            Tier::AllPrefix => 2,
            Tier::Most => 3,
            Tier::MostPrefix => 4,
        }
    }

    /// The tier SQL calls `number` ([`Tier::number`]).
    pub(super) fn of_number(number: i64) -> Option<Tier> {
        Tier::ORDER.into_iter().find(|tier| tier.number() == number)
    }

    /// How the search log names it, as orrery's does.
    pub fn name(self) -> &'static str {
        match self {
            Tier::All => "all",
            Tier::AllPrefix => "all_prefix",
            Tier::Most => "most",
            Tier::MostPrefix => "most_prefix",
        }
    }
}

/// Push the table `matched(id, tier, words, relevance)` for a `WITH`: every
/// project, event or page (`id`) that reaches a tier for `reading`'s terms,
/// with the best it reaches ([`Tier::number`]), and, matched as that tier
/// matches, how many of the terms it has and how relevant they make it
/// ([`Rank::Relevance`]), the terms as rare as `weights` says. Without
/// `weights` nothing is relevant. It's `strong` when every term it has is
/// in its name or its summary (what it says of itself besides its
/// description), matched as its tier matches: only what a description
/// alone makes it match may be a word in passing, which the finders' judge
/// is asked about ([`super::relevance`]). Every tier is reached by what
/// reaches the last, at least half the terms by the start of their words,
/// since a term found whole is found by its start. Only the term `reading` lets be found
/// by its start is ([`Reading::by_start`]); the rest are the same whole and
/// by their start, so a finished search, which has none, reaches only the
/// whole-word tiers. The Project Finder's events, and the Event Finder's,
/// are matched alike.
pub(super) fn push_matched_table(
    qb: &mut QueryBuilder<Sqlite>,
    reading: &Reading,
    weights: Option<&Weights>,
) {
    let every = reading.terms.len();
    let most = Tier::most(every);
    let whole = || reading.each_fts(PhraseMatch::WholeWord);
    let by_start = || reading.each_fts(PhraseMatch::Prefix);

    qb.push(format!(
        "matched(id, tier, words, relevance, strong) AS (\
         SELECT id, tier, \
         CASE WHEN tier IN ({all}, {some}) THEN whole ELSE by_start END, \
         CASE WHEN tier IN ({all}, {some}) THEN whole_relevance ELSE by_start_relevance END, \
         CASE WHEN tier IN ({all}, {some}) THEN whole = whole_said ELSE by_start = by_start_said END \
         FROM (SELECT *, CASE WHEN whole = {every} THEN {all} \
         WHEN by_start = {every} THEN {all_by_start} \
         WHEN whole >= {most} THEN {some} ELSE {some_by_start} END AS tier \
         FROM (SELECT id, ",
        all = Tier::All.number(),
        all_by_start = Tier::AllPrefix.number(),
        some = Tier::Most.number(),
        some_by_start = Tier::MostPrefix.number(),
    ));
    push_count(qb, whole(), Columns::Anywhere);
    qb.push(" AS whole, ");
    push_count(qb, by_start(), Columns::Anywhere);
    qb.push(" AS by_start, ");
    push_count(qb, whole(), Columns::NameOrSummary);
    qb.push(" AS whole_said, ");
    push_count(qb, by_start(), Columns::NameOrSummary);
    qb.push(" AS by_start_said, ");
    match weights {
        Some(weights) => {
            push_relevance(qb, whole().zip(weights.whole.iter().copied()));
            qb.push(" AS whole_relevance, ");
            push_relevance(qb, by_start().zip(weights.by_start.iter().copied()));
        }
        None => {
            qb.push("0.0 AS whole_relevance, 0.0");
        }
    }
    qb.push(
        " AS by_start_relevance \
         FROM (SELECT DISTINCT entity_id AS id FROM entities_fts WHERE entities_fts MATCH ",
    );
    qb.push_bind(words::either(by_start().map(|fts| format!("({fts})"))));
    qb.push(format!(")) WHERE by_start >= {most}))"));
}

/// Push everything from `FROM` through the conditions, of what any of
/// `searches` lists. They're the same words, so they match alike.
fn push_any_of(qb: &mut QueryBuilder<Sqlite>, searches: &[FinderQuery], now: &TimeString) {
    let Some(first) = searches.first() else {
        qb.push(" FROM entities e WHERE 0");
        return;
    };
    debug_assert!(searches.iter().all(|search| search.phrase == first.phrase));
    first.push_from(qb);
    qb.push(" AND (0");
    for search in searches {
        qb.push(" OR (1");
        search.push_conditions(qb, now);
        qb.push(")");
    }
    qb.push(")");
}

/// The weak matches for `reading` among what `push_listed` lists, the
/// most relevant first ([`Rank::Relevance`]), then by id: at most
/// [`relevance::MOST`] of them, the most the judge is asked about. A match
/// is weak when a term it has is only in its description
/// ([`push_matched_table`]'s `strong`). `push_listed` pushes everything from
/// `FROM`, joining the matches as `m`, through the conditions.
pub(super) async fn weak_matches(
    pool: &SqlitePool,
    reading: &Reading,
    push_listed: impl FnOnce(&mut QueryBuilder<Sqlite>),
) -> Result<Vec<String>, Error> {
    let weights = weights(pool, reading).await?;
    let mut qb = QueryBuilder::new("WITH ");
    push_matched_table(&mut qb, reading, Some(&weights));
    qb.push(" SELECT e.target");
    push_listed(&mut qb);
    qb.push(" AND NOT m.strong ORDER BY m.relevance DESC, e.target LIMIT ");
    qb.push_bind(relevance::MOST as i64);
    Ok(qb.build_query_scalar().fetch_all(pool).await?)
}

/// Push a condition leaving out `off_topic`, the ids a judge left out of a
/// search ([`relevance`]), of what `id` names.
pub(super) fn push_not_off_topic(qb: &mut QueryBuilder<Sqlite>, id: &str, off_topic: &[String]) {
    if off_topic.is_empty() {
        return;
    }
    qb.push(format!(" AND {id} NOT IN ("));
    let mut ids = qb.separated(", ");
    for off in off_topic {
        ids.push_bind(off.clone());
    }
    qb.push(")");
}

/// Push how many of `matches`, FTS5 queries, what `id` names matches in
/// `columns` of its text.
fn push_count(
    qb: &mut QueryBuilder<Sqlite>,
    matches: impl Iterator<Item = String>,
    columns: Columns,
) {
    qb.push("(0");
    for fts in matches {
        qb.push(" + ");
        push_matched(qb, "id", &fts, columns);
    }
    qb.push(")");
}

/// Push the relevance `matches` give what `id` names: each an FTS5 query
/// and how rare what it matches is, counting that much when it matches,
/// and [`NAME_WEIGHT`] times that much when it matches in the name.
fn push_relevance(qb: &mut QueryBuilder<Sqlite>, matches: impl Iterator<Item = (String, f64)>) {
    qb.push("(0");
    for (fts, rarity) in matches {
        qb.push(" + CASE WHEN ");
        push_matched(qb, "id", &fts, Columns::Name);
        qb.push(" THEN ");
        qb.push_bind(NAME_WEIGHT * rarity);
        qb.push(" WHEN ");
        push_matched(qb, "id", &fts, Columns::Anywhere);
        qb.push(" THEN ");
        qb.push_bind(rarity);
        qb.push(" ELSE 0.0 END");
    }
    qb.push(")");
}

/// Where in what the index holds of a project or event a match is looked
/// for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Columns {
    /// Its name or the rest of its text.
    Anywhere,

    Name,

    /// Its name, or what it says of itself besides its description.
    NameOrSummary,
}

impl Columns {
    /// `fts` matching only within it.
    fn fts(self, fts: &str) -> String {
        match self {
            Columns::Anywhere => fts.to_owned(),
            Columns::Name => format!("{{title}} : ({fts})"),
            Columns::NameOrSummary => format!("{{title summary}} : ({fts})"),
        }
    }
}

/// Push SQL that is 1 when what `id` names matches the FTS5 query `fts`
/// in `columns` of its text, and 0 when it doesn't.
fn push_matched(qb: &mut QueryBuilder<Sqlite>, id: &str, fts: &str, columns: Columns) {
    qb.push(format!(
        "({id} IN (SELECT entity_id FROM entities_fts WHERE entities_fts MATCH "
    ));
    qb.push_bind(columns.fts(fts));
    qb.push("))");
}

/// How rare each of a search's terms is, matched each way, for best match
/// ([`Rank::Relevance`]), in the order of its terms. A term not found by its
/// start ([`Reading::by_start`]) is as rare each way.
pub(super) struct Weights {
    /// Matched as whole words.
    whole: Vec<f64>,

    /// Matched by the start of their words.
    by_start: Vec<f64>,
}

/// How rare each of `terms` is, matched each way, for best match
/// ([`Rank::Relevance`]): `ln(N / df)`, with `N` how many projects and events
/// a finder could ever list, and `df` how many of those have the term
/// ([`corpus_counts`]). A term none has
/// weighs nothing. Orrery counts the same things the same way, so the two
/// finders rank alike.
async fn weights(pool: &SqlitePool, reading: &Reading) -> Result<Weights, Error> {
    let terms = reading.terms.len();
    let ftses: Vec<String> = [PhraseMatch::WholeWord, PhraseMatch::Prefix]
        .into_iter()
        .flat_map(|how| reading.each_fts(how))
        .collect();
    let (corpus, having) = corpus_counts(pool, &ftses).await?;
    let corpus = corpus as f64;
    let rarities = |first: usize| -> Vec<f64> {
        having[first..first + terms]
            .iter()
            .map(|having| match *having > 0 {
                true => (corpus / *having as f64).ln(),
                false => 0.0,
            })
            .collect()
    };
    Ok(Weights {
        whole: rarities(0),
        by_start: rarities(terms),
    })
}

/// How many projects and events a finder could ever list there are (every
/// published event, and every published project of a status listed when
/// inactive that isn't flagged, a duplicate or a test), and how many of
/// them match each of `ftses`, FTS5 queries, anywhere in their text, in
/// order: how rare a word is, as orrery's word index counts it.
pub(super) async fn corpus_counts(
    pool: &SqlitePool,
    ftses: &[String],
) -> Result<(i64, Vec<i64>), Error> {
    let mut qb = QueryBuilder::new(
        "WITH corpus(id) AS (SELECT e.target FROM entities e \
         LEFT JOIN projects p ON e.kind = 'Project' AND p.project_id = e.target \
         WHERE e.publish = 1 AND (e.kind = 'Event' OR (e.kind = 'Project'",
    );
    push_listing_rule(&mut qb, &ProjectStatus::LISTED_WHEN_INACTIVE);
    qb.push("))) SELECT COUNT(*)");
    for fts in ftses {
        qb.push(", COALESCE(SUM(");
        push_matched(&mut qb, "id", fts, Columns::Anywhere);
        qb.push("), 0)");
    }
    qb.push(" FROM corpus");

    let row = qb.build().fetch_one(pool).await?;
    let having = (1..=ftses.len())
        .map(|column| row.try_get::<i64, _>(column))
        .collect::<Result<Vec<i64>, _>>()?;
    Ok((row.try_get::<i64, _>(0)?, having))
}

/// The projects and events whose name is exactly the words of `phrase`, as
/// a search reads them ([`words::typed`]): its case, accents, apostrophes,
/// spacing and punctuation aside. Orrery's finder knows its exact names the
/// same way. The index's names are read into words much as a search reads
/// them, so those starting with the words are found there, and the names
/// that are nothing more are kept.
async fn exact_names(pool: &SqlitePool, phrase: &str) -> Result<Vec<String>, Error> {
    let typed = words::typed(phrase);
    if typed.is_empty() {
        return Ok(Vec::new());
    }

    let starting: Vec<(String, String)> =
        sqlx::query_as("SELECT entity_id, title FROM entities_fts WHERE entities_fts MATCH ?")
            .bind(format!("{{title}} : ^{}", fts_string(&typed.join(" "))))
            .fetch_all(pool)
            .await?;
    Ok(starting
        .into_iter()
        .filter(|(_, name)| words::typed(name) == typed)
        .map(|(id, _)| id)
        .collect())
}

/// `phrase`, its words in order, as an FTS5 query for what has it with its
/// last word at the start of a word, singular or plural alike: what best
/// match ranks names by ([`FinderQuery::name_phrase`]).
fn phrase_prefix(phrase: &str) -> String {
    let singular = phrase
        .strip_suffix('s')
        .filter(|singular| !singular.is_empty())
        .unwrap_or(phrase);
    format!("{}*", fts_string(singular))
}

/// When a result was last updated: the activity log's latest change to it,
/// copied into `page_last_changes`, else when it was made.
fn push_last_change(qb: &mut QueryBuilder<Sqlite>) {
    qb.push(
        "COALESCE((SELECT lc.changed FROM page_last_changes lc WHERE lc.target_id = e.target), \
         p.created, ev.created)",
    );
}

/// Narrow to what carries the tag `tag`, ignoring case: `table` holds the
/// tags against `id_column`, which `target` is matched to.
pub(super) fn push_tag_condition(
    qb: &mut QueryBuilder<Sqlite>,
    table: &str,
    id_column: &str,
    target: &str,
    tag: &str,
) {
    qb.push(format!(
        " AND EXISTS (SELECT 1 FROM {table} t WHERE t.{id_column} = {target} AND t.tag = "
    ));
    qb.push_bind(tag.trim().to_string());
    qb.push(" COLLATE NOCASE)");
}

/// Narrow what `catalogue` lists to what's in the United States
/// ([`Filter::WithinUsa`]) or outside them ([`Filter::OutsideUsa`]), by the
/// regions each is cached as falling in ([`crate::region`]), as orrery's
/// `push_usa_condition`. What can be done anywhere is in both; what has no
/// footprint is in neither, there being no telling where it is.
fn push_usa_condition(qb: &mut QueryBuilder<Sqlite>, catalogue: &Catalogue, filter: Filter) {
    let row = catalogue.row;
    match filter {
        Filter::WithinUsa => {
            qb.push(" AND (");
            push_in_regions(qb, catalogue, &[USA_REGION]);
        }
        Filter::OutsideUsa => {
            qb.push(format!(
                " AND ((({row}.regions IS NOT NULL OR {row}.point IS NOT NULL) AND NOT "
            ));
            push_in_regions(qb, catalogue, &[USA_REGION]);
            qb.push(")");
        }
        _ => return,
    }
    qb.push(format!(" OR {row}.location_type = "));
    qb.push_bind(ANYWHERE);
    qb.push(")");
}

/// What can be done from anywhere, whenever someone likes: a project (`p`)
/// open anywhere in the world, that hasn't said it's tied to a schedule, a
/// season or nature's timing, and isn't taken part in only at a specific
/// place or event. What doesn't say when or how has no barrier it's said.
/// Darlene's "anywhere, anytime", as orrery's `ANYWHERE_ANYTIME`: the
/// finder's filter, and the group a search near a place lists apart.
fn push_anywhere_anytime(qb: &mut QueryBuilder<Sqlite>) {
    qb.push("(p.location_type = ");
    qb.push_bind(ANYWHERE);
    qb.push(format!(
        " AND p.take_part_when IN ('', '{anytime}') \
         AND (p.take_part_online = 1 OR p.take_part_at_home = 1 OR p.take_part_outdoors = 1 \
         OR p.take_part_at_a_place = 0))",
        anytime = When::Anytime.key(),
    ));
}

fn push_project_filter(qb: &mut QueryBuilder<Sqlite>, filter: Filter) {
    match filter {
        Filter::Online => {
            qb.push(" AND p.entirely_online = 1");
        }
        Filter::ClassroomMaterials => {
            qb.push(" AND p.classroom_materials != ''");
        }
        Filter::MobileApp => {
            qb.push(
                " AND (p.mobile_app_url != '' OR p.mobile_app_url_android != '' \
                 OR p.mobile_app_url_ios != '')",
            );
        }
        Filter::Affiliate => {
            qb.push(" AND p.is_affiliate = 1");
        }
        Filter::FederallyFunded => {
            qb.push(" AND p.us_federally_funded = 1");
        }
        // A project that can be done anywhere is in both. One with no
        // footprint is in neither, there being no telling where it is.
        Filter::WithinUsa | Filter::OutsideUsa => push_usa_condition(qb, &PROJECTS, filter),
        Filter::NationalScienceFoundation => {
            qb.push(
                " AND (EXISTS (SELECT 1 FROM project_tags t WHERE t.project_id = p.project_id \
                 AND t.tag IN ('nsf', 'national science foundation') COLLATE NOCASE) \
                 OR EXISTS (SELECT 1 FROM project_sponsors s WHERE s.project_id = p.project_id \
                 AND s.sponsor = ",
            );
            qb.push_bind(NSF_SPONSOR);
            qb.push("))");
        }
        Filter::OnlyOutdoors => {
            qb.push(" AND p.outdoors = 1 AND p.indoors = 0");
        }
        Filter::Indoors => {
            qb.push(" AND p.indoors = 1");
        }
        Filter::Outdoors => {
            qb.push(" AND p.outdoors = 1");
        }
        Filter::FromHome => {
            qb.push(" AND (p.take_part_online = 1 OR p.take_part_at_home = 1)");
        }
        Filter::AnywhereAnytime => {
            qb.push(" AND ");
            push_anywhere_anytime(qb);
        }
        Filter::Zooniverse => push_zooniverse_affiliate_filter(qb),
        Filter::AllStatuses => {}
    }
}

/// Narrow events (`events ev`) to those that can be joined online.
pub(super) fn push_online_event_condition(qb: &mut QueryBuilder<Sqlite>) {
    qb.push(" AND ");
    qb.push(OnlineEvents::Joinable.test());
}

/// What makes an event an online one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum OnlineEvents {
    /// It can be joined online: held only online, or held in person and
    /// also online.
    Joinable,

    /// It's held only online.
    Only,
}

impl OnlineEvents {
    /// Whether an event (`events ev`) is one, as an SQL expression.
    pub(super) fn test(self) -> &'static str {
        match self {
            OnlineEvents::Joinable => "(ev.entirely_online = 1 OR ev.also_online = 1)",
            OnlineEvents::Only => "(ev.entirely_online = 1)",
        }
    }
}

/// SQL true when an event (`events ev`) is held somewhere: neither only
/// online nor wherever people are, whatever point or regions it has.
pub(super) fn held_somewhere() -> String {
    format!(
        "(ev.location_type != '{ANYWHERE}' AND NOT {})",
        OnlineEvents::Only.test()
    )
}

/// SQL true when an event (`events ev`) can be done anywhere, and can't be
/// joined online.
pub(super) fn done_anywhere() -> String {
    format!(
        "(ev.location_type = '{ANYWHERE}' AND NOT {})",
        OnlineEvents::Joinable.test()
    )
}

/// Push SQL true when `catalogue`'s row falls in any of the regions
/// `names`, as the region cache has it ([`crate::region`]): its footprint
/// reaches far enough into one, by the rule exchanges match by. A US
/// state is the region of the same name, so that a state's neighbours,
/// which its bounding box takes in a little of, are no part of it. Never
/// NULL, so `NOT` it is true outside them. As orrery's `push_in_regions`.
pub(super) fn push_in_regions(
    qb: &mut QueryBuilder<Sqlite>,
    catalogue: &Catalogue,
    names: &[&str],
) {
    let Catalogue {
        id,
        regions,
        regions_owner,
        ..
    } = catalogue;
    qb.push(format!(
        "COALESCE({id} IN (SELECT c.{regions_owner} FROM {regions} c \
         JOIN regions r ON r.region_id = c.region_id WHERE r.name IN ("
    ));
    let mut separated = qb.separated(", ");
    for name in names {
        separated.push_bind((*name).to_owned());
    }
    qb.push(")), 0)");
}

/// The names of `states`' regions, which are theirs.
fn region_names<'s>(states: &[&'s UsState]) -> Vec<&'s str> {
    states.iter().map(|state| state.name).collect()
}

/// SQL true when `table` can be joined from anywhere: online, global, or,
/// for an event, also online.
fn joinable_anywhere(table: Located) -> String {
    let t = table.alias();
    let also_online = match table {
        Located::Project => "",
        Located::Event => " OR ev.also_online = 1",
    };
    format!("({t}.entirely_online = 1 OR {t}.location_type = '{ANYWHERE}'{also_online})")
}

/// Narrow to what falls in any of the states ([`push_in_regions`]), or can
/// be joined from anywhere, and so is in every state.
fn push_state_conditions(qb: &mut QueryBuilder<Sqlite>, states: &[&UsState]) {
    let names = region_names(states);
    qb.push(" AND (");
    for (index, table) in [Located::Project, Located::Event].into_iter().enumerate() {
        if index > 0 {
            qb.push(" OR ");
        }
        qb.push("(");
        push_in_regions(qb, table.catalogue(), &names);
        qb.push(format!(" OR {})", joinable_anywhere(table)));
    }
    qb.push(")");
}

/// Which kind of result a nearness reads, by the alias its table goes under.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Located {
    /// `projects p`
    Project,
    /// `events ev`
    Event,
}

impl Located {
    pub(super) fn alias(self) -> &'static str {
        match self {
            Located::Project => "p",
            Located::Event => "ev",
        }
    }

    /// What its rows are listed from, their region cache among it.
    fn catalogue(self) -> &'static Catalogue {
        match self {
            Located::Project => &PROJECTS,
            Located::Event => &EVENTS,
        }
    }

    /// How far away something online or global counts as.
    fn online_km(self) -> f64 {
        match self {
            Located::Project => ONLINE_PROJECT_KM,
            Located::Event => ONLINE_EVENT_KM,
        }
    }
}

/// SQL that is true when the `regions` footprint of `table` can be measured
/// on the ellipsoid.
///
/// `ST_Distance(.., 1)` and `ST_Area(.., 1)` join each pair of vertices by
/// the shorter geodesic, while the stored coordinates describe the polygon on
/// the flat longitude/latitude plane. The two readings agree only while no
/// polygon part spans half the globe: a part that wide is either the whole
/// world or a ring drawn the long way round, and measures as some other
/// shape. The test is per part because a region crossing the antimeridian is
/// stored as parts either side of it, as New Zealand, Alaska and the United
/// States are, and each of those parts measures correctly.
///
/// Orrery's `measurable_as_geography` makes the same per-part test. SpatiaLite
/// additionally needs every longitude within +/-180: PostGIS wraps a vertex
/// drawn past 180 degrees back onto the globe, but SpatiaLite's distance does
/// not, so a box drawn from 170 to 190 degrees measures hundreds of
/// kilometres too far from anyone just east of the antimeridian.
pub(super) fn measurable_footprint(table: Located) -> String {
    let t = table.alias();

    format!(
        "({t}.regions IS NOT NULL \
          AND MbrMinX({t}.regions) >= -180 AND MbrMaxX({t}.regions) <= 180 \
          AND NOT EXISTS ( \
            WITH RECURSIVE part(n) AS ( \
              SELECT 1 UNION ALL SELECT n + 1 FROM part WHERE n < NumGeometries({t}.regions) \
            ) \
            SELECT 1 FROM part \
            WHERE MbrMaxX(GeometryN({t}.regions, n)) - MbrMinX(GeometryN({t}.regions, n)) >= 180 \
          ))"
    )
}

/// Push the searcher's location as a SpatiaLite point.
pub(super) fn push_search_point(qb: &mut QueryBuilder<Sqlite>, latitude: f64, longitude: f64) {
    qb.push("MakePoint(");
    qb.push_bind(longitude);
    qb.push(", ");
    qb.push_bind(latitude);
    qb.push(", 4326)");
}

/// Push how far, in kilometres, the project or event `table` reads is from
/// the point, for ranking by nearness: orrery's `project_distance` and
/// `event_distance`, through its `effective_distance` (core 0303).
///
/// An area that isn't global ranks by its distance plus a size term,
/// `online * s / (online + s)` with `s` the square root of its area: it grows
/// with the area, so a smaller area beats a larger one as far away, but
/// never reaches the online distance, so an area covering the searcher beats
/// everything online or global however big it is. A point ranks by its
/// distance; something online or global with nothing to measure, at the
/// online distance; anything else, at [`UNMEASURED_KM`]. An event counts as
/// no farther than the online distance when it can also be joined online,
/// and [`EVENT_KM_PER_DAY`] farther for each day until its next session.
pub(super) fn push_distance(
    qb: &mut QueryBuilder<Sqlite>,
    table: Located,
    latitude: f64,
    longitude: f64,
    now: &TimeString,
) {
    let t = table.alias();
    let online = table.online_km();
    let measurable = measurable_footprint(table);

    qb.push("(");
    if table == Located::Event {
        qb.push("MIN(");
    }
    qb.push(format!(
        "COALESCE(CASE WHEN {t}.location_type != '{ANYWHERE}' AND {measurable} THEN \
         ST_Distance({t}.regions, "
    ));
    push_search_point(qb, latitude, longitude);
    qb.push(format!(
        ", 1) / 1000.0 + COALESCE((SELECT {online:.1} * s / ({online:.1} + s) \
         FROM (SELECT SQRT(ST_Area({t}.regions, 1)) / 1000.0 AS s) WHERE s > 0), 0.0) END, \
         CASE WHEN {t}.location_type != '{ANYWHERE}' AND {t}.point IS NOT NULL \
         AND NOT (ST_X({t}.point) = 0 AND ST_Y({t}.point) = 0) THEN ST_Distance({t}.point, "
    ));
    push_search_point(qb, latitude, longitude);
    qb.push(format!(
        ", 1) / 1000.0 END, \
         CASE WHEN {t}.entirely_online = 1 OR {t}.location_type = '{ANYWHERE}' THEN {online:.1} END, \
         {UNMEASURED_KM:.1})"
    ));
    if table == Located::Event {
        qb.push(format!(
            ", CASE WHEN ev.also_online = 1 THEN {online:.1} ELSE {UNMEASURED_KM:.1} END) \
             + COALESCE(MAX(0.0, julianday((SELECT MIN(i.begin) FROM event_instances i \
             WHERE i.event_id = ev.event_id AND i.begin >= "
        ));
        qb.push_bind(now.clone());
        qb.push(format!(")) - julianday("));
        qb.push_bind(now.clone());
        qb.push(format!(")), 0.0) * {EVENT_KM_PER_DAY:.1}"));
    }
    qb.push(")");
}

/// Push a result's footprint, in square metres, smaller being more local,
/// for ranking a search of `states`: a point is as local as can be (0), an
/// area is its own size, and what's online or global, an area too wide to
/// measure, and anything with no footprint get [`SENTINEL_AREA`], to sort
/// after everything geographically specific. So does an event held outside
/// the states and listed because it can also be joined online, which
/// orrery ranks by its footprint, as local as one held in them.
fn push_area(qb: &mut QueryBuilder<Sqlite>, states: &[&UsState]) {
    qb.push("CASE");
    for table in [Located::Project, Located::Event] {
        let t = table.alias();
        let measurable = measurable_footprint(table);
        let kind = match table {
            Located::Project => "Project",
            Located::Event => "Event",
        };
        qb.push(format!(
            " WHEN e.kind = '{kind}' THEN CASE \
             WHEN {t}.location_type = '{ANYWHERE}' OR {t}.entirely_online = 1 THEN {SENTINEL_AREA:.1} \
             WHEN NOT "
        ));
        push_in_regions(qb, table.catalogue(), &region_names(states));
        qb.push(format!(
            " THEN {SENTINEL_AREA:.1} \
             WHEN {t}.regions IS NOT NULL THEN CASE WHEN {measurable} \
               THEN COALESCE(ST_Area({t}.regions, 1), {SENTINEL_AREA:.1}) \
               ELSE {SENTINEL_AREA:.1} END \
             WHEN {t}.point IS NOT NULL THEN 0.0 \
             ELSE {SENTINEL_AREA:.1} END"
        ));
    }
    qb.push(format!(" ELSE {SENTINEL_AREA:.1} END, "));
}

/// How many people have joined each project and event, as a JSON object by
/// its id, cached on each frontend instance: what puts the most joined first,
/// for the Affiliate filter's ranking and for best match, as orrery's
/// `JOINS` does. The joins are user-service's to count, which it does for
/// every project and event at once (`user.joins.count_all`).
#[derive(Clone)]
struct JoinCounts;

impl LazyCached for JoinCounts {
    fn cache_key(&self) -> String {
        "join_counts".to_string()
    }

    fn max_age(&self) -> Duration {
        Duration::from_secs(60 * 60)
    }

    async fn fetch_fresh(&self) -> Result<String, Error> {
        let counts: JoinCountsByProjectsResponse =
            common::service::request("user.joins.count_all", ()).await?;
        let by_target: serde_json::Map<String, serde_json::Value> = counts
            .counts
            .into_iter()
            .map(|(target, count)| (target, count.total.into()))
            .collect();
        Ok(serde_json::Value::Object(by_target).to_string())
    }
}

/// Push the `joined` table, each project's and event's join count by its
/// id, read from [`JoinCounts`] as a table of a `WITH`, for a query that ranks
/// by it ([`push_joins`]). It's made once, and SQLite indexes it for the
/// lookups, where reading the cached JSON row by row would parse it every
/// time.
fn push_joined(qb: &mut QueryBuilder<Sqlite>) {
    qb.push("joined(target, joins) AS MATERIALIZED (SELECT key, value FROM json_each(");
    push_cached_value(qb, &JoinCounts);
    qb.push("))");
}

/// Push how many people have joined the result, from the `joined` table
/// ([`push_joined`]); none when it's not there, or nothing is cached.
fn push_joins(qb: &mut QueryBuilder<Sqlite>) {
    qb.push("COALESCE((SELECT j.joins FROM joined j WHERE j.target = e.target), 0)");
}

#[cfg(test)]
mod tests;
