//! What the finders search for, and the SQL that finds it, as orrery's
//! `src/finder/query.rs` searches: one query of projects and events
//! together, their conditions found kind by kind, ranked by how popular an
//! Affiliate is, how near or local a result is, whether its name holds the
//! words, and then the order asked for.
//!
//! Every search that promises what the finder would list runs through here:
//! the Project Finder, the public `/p/finder` API, the concierge, and the
//! home page's list of what's near the visitor, which ranks by the same
//! nearness ([`push_distance`]).

use std::time::Duration;

use anyhow::Error;
use common::{message::user::JoinCountsByProjectsResponse, shared::db, timestring::TimeString};
use sqlx::{QueryBuilder, Sqlite, SqlitePool};

use crate::{
    catalogue::{Catalogue, EVENTS, PROJECTS},
    choice::{ChoiceList, ChoiceLists, OrreryValue, ValueKey, push_picks_any},
    geocode::us_states::{self, UsState},
    lazy_cache::{LazyCached, get_cached, push_cached_value},
    project::{
        linked_platform::{push_zooniverse_affiliate_filter, zooniverse_affiliates},
        location::ANYWHERE,
        push_listed_project,
        where_and_how::When,
    },
};

/// How far away, in kilometres, an online or global project counts as when
/// ranking by nearness: orrery's `project_distance`.
const ONLINE_PROJECT_KM: f64 = 200.0;

/// How far away, in kilometres, an online or global event counts as, and one
/// that can also be joined online counts as at most: orrery's
/// `event_distance`.
const ONLINE_EVENT_KM: f64 = 100.0;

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
    /// what more people have joined, then the most recently changed.
    /// Without a phrase to match, it's newest first.
    Phrase,
}

impl Sort {
    pub const ALL: [Sort; 5] = [
        Sort::Created,
        Sort::CreatedDescending,
        Sort::Updated,
        Sort::UpdatedDescending,
        Sort::Phrase,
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
        }
    }
}

/// One finder search, independent of which page of it is wanted.
#[derive(Clone, Debug, PartialEq)]
pub struct FinderQuery {
    pub phrase: String,

    /// How the phrase is read: as typed, by the finder, or word by word, by
    /// the concierge, which gives keywords rather than a phrase.
    pub phrase_style: PhraseStyle,

    /// The place searched from, as the location box names it.
    pub location: String,
    pub longitude: Option<f64>,
    pub latitude: Option<f64>,

    /// The values chosen of the lists, by slug.
    pub activity: Vec<String>,
    pub topic: Vec<String>,
    pub audience: Vec<String>,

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
}

impl Default for FinderQuery {
    /// The search the Project Finder runs when nothing has been narrowed.
    fn default() -> Self {
        FinderQuery {
            phrase: String::new(),
            phrase_style: PhraseStyle::Phrase,
            location: String::new(),
            longitude: None,
            latitude: None,
            activity: Vec::new(),
            topic: Vec::new(),
            audience: Vec::new(),
            filters: Vec::new(),
            sort: Sort::default(),
            tag: String::new(),
            sdg: String::new(),
            events: true,
            projects: true,
            active: true,
            in_person: false,
            leave_out_anywhere_anytime: false,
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
}

/// Which ranking terms come first in a search's `ORDER BY`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Rank {
    Popularity,
    Area,
    Distance,

    /// The name that is the phrase, for best match.
    ExactName,

    /// The names the phrase is in.
    Phrase,
    Requested(Sort),
}

impl Rank {
    /// Whether the rank orders by how many people have joined.
    fn by_joins(self) -> bool {
        matches!(self, Rank::Popularity | Rank::Requested(Sort::Phrase))
    }
}

/// Where a search is centred, if it is.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Place {
    /// A location naming a US state: the box around it narrows the results,
    /// and they rank by how local they are.
    State(&'static UsState),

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
        params
    }

    pub fn has_phrase(&self) -> bool {
        self.phrase.split_whitespace().next().is_some()
    }

    /// The order the Project Finder's page lists in when none is asked for:
    /// the best matches first for a search with a phrase, the most recently
    /// changed first for one without.
    pub fn usual_sort(&self) -> Sort {
        if self.has_phrase() {
            Sort::Phrase
        } else {
            Sort::UpdatedDescending
        }
    }

    /// The order the results are in: the one asked for, except that best
    /// match, with no phrase to match, is newest first.
    pub fn sort_meant(&self) -> Sort {
        match self.sort {
            Sort::Phrase if !self.has_phrase() => Sort::UpdatedDescending,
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

    /// The projects it would find that can be done anywhere, anytime,
    /// wherever it's centred: the group the Project Finder lists apart from
    /// what's near a place.
    pub fn anywhere_anytime(&self) -> FinderQuery {
        let mut group = FinderQuery {
            location: String::new(),
            longitude: None,
            latitude: None,
            leave_out_anywhere_anytime: false,
            ..self.clone()
        };
        if !group.has(Filter::AnywhereAnytime) {
            group.filters.push(Filter::AnywhereAnytime);
        }
        group
    }

    /// Whether the search asks for something only a project can be: an
    /// activity, a Sustainable Development Goal, or a filter of
    /// [`Filter::only_projects`]. Such a search finds no events.
    pub fn only_projects(&self) -> bool {
        !self.activity.is_empty()
            || !self.sdg.trim().is_empty()
            || self.filters.iter().any(|filter| filter.only_projects())
    }

    /// The phrase as an FTS5 query, matching as `how` says.
    fn fts_term(&self, how: PhraseMatch) -> String {
        fts_term(&self.phrase, self.phrase_style, how)
    }

    /// Location only narrows a search that takes in projects; a search of
    /// events alone isn't centred anywhere. A state wins over a point, and a
    /// point needs both coordinates.
    pub fn place(&self) -> Option<Place> {
        if !self.projects {
            return None;
        }

        if let Some(state) = us_states::named_state(&self.location) {
            return Some(Place::State(state));
        }

        match (self.longitude, self.latitude) {
            (Some(longitude), Some(latitude)) => Some(Place::Point {
                longitude,
                latitude,
            }),
            _ => None,
        }
    }

    /// The ranking terms in order, most significant first. The Affiliate
    /// filter's popularity outranks location, location outranks how well the
    /// name matches the words, and all of them outrank the order asked for.
    fn ranks(&self) -> Vec<Rank> {
        let mut ranks = Vec::new();

        if self.projects {
            if self.has(Filter::Affiliate) {
                ranks.push(Rank::Popularity);
            }

            match self.place() {
                Some(Place::State(_)) => ranks.push(Rank::Area),
                Some(Place::Point { .. }) => ranks.push(Rank::Distance),
                None => {}
            }
        }

        if self.sort_meant() == Sort::Phrase {
            ranks.push(Rank::ExactName);
        }
        if self.projects && self.has_phrase() {
            ranks.push(Rank::Phrase);
        }

        ranks.push(Rank::Requested(self.sort_meant()));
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
        if self.has(Filter::Zooniverse) {
            zooniverse_affiliates().await?;
        }
        if self.ranks_by_joins()
            && let Err(e) = get_cached(&JoinCounts).await
        {
            tracing::warn!("finder ranking without join counts: {e}");
        }
        Ok(())
    }

    fn push_from(qb: &mut QueryBuilder<Sqlite>) {
        qb.push(
            " FROM entities e \
             LEFT JOIN projects p ON e.kind = 'Project' AND p.project_id = e.target \
             LEFT JOIN events ev ON e.kind = 'Event' AND ev.event_id = e.target \
             WHERE e.publish = 1",
        );
    }

    /// The whole condition after `WHERE e.publish = 1`: which projects and
    /// which events may be listed, each found from its own table, and then
    /// the box around a state, which applies to both.
    fn push_conditions(&self, qb: &mut QueryBuilder<Sqlite>, how: PhraseMatch, now: &TimeString) {
        qb.push(
            " AND ((e.kind = 'Project' AND e.target IN (SELECT p.project_id FROM projects p WHERE ",
        );
        self.push_project_conditions(qb, how);
        qb.push(
            ")) OR (e.kind = 'Event' AND e.target IN (SELECT ev.event_id FROM events ev WHERE ",
        );
        self.push_event_conditions(qb, how, now);
        qb.push(")))");

        if let Some(Place::State(state)) = self.place() {
            push_state_conditions(qb, state);
        }
    }

    /// A project flagged, marked a duplicate or a test is never listed, nor
    /// is a hidden one: [`push_listed_project`]. "Any status" lists what's
    /// inactive as well, as unchecking "active" does. Orrery's drops the
    /// status condition altogether, which would list hidden projects too,
    /// against the rule both servers document.
    fn push_project_conditions(&self, qb: &mut QueryBuilder<Sqlite>, how: PhraseMatch) {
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

        if self.has_phrase() {
            qb.push(" AND p.project_id IN (SELECT entity_id FROM entities_fts WHERE entities_fts MATCH ");
            qb.push_bind(self.fts_term(how));
            qb.push(")");
        }

        if matches!(self.place(), Some(Place::Point { .. })) {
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
    fn push_event_conditions(
        &self,
        qb: &mut QueryBuilder<Sqlite>,
        how: PhraseMatch,
        now: &TimeString,
    ) {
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

        if self.has_phrase() {
            push_event_phrase(qb, &self.phrase, self.phrase_style, how);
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
        if matches!(self.place(), Some(Place::Point { .. })) {
            qb.push(
                " AND (ev.regions IS NOT NULL OR ev.point IS NOT NULL \
                 OR ev.entirely_online = 1 OR ev.also_online = 1 OR ev.location_type = ",
            );
            qb.push_bind(ANYWHERE);
            qb.push(")");
        }
    }

    fn push_order(&self, qb: &mut QueryBuilder<Sqlite>, now: &TimeString) {
        qb.push(" ORDER BY ");

        for rank in self.ranks() {
            match rank {
                Rank::Popularity => {
                    push_joins(qb);
                    qb.push(" DESC, ");
                }
                Rank::Area => {
                    if let Some(Place::State(state)) = self.place() {
                        push_area(qb, state);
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
                    // The name that is the phrase, whatever its case and
                    // spacing, first: a search for "eBird" finds eBird before
                    // the trackers named after it.
                    qb.push("CASE WHEN lower(trim(COALESCE(p.name, ev.name))) = lower(");
                    qb.push_bind(self.phrase.split_whitespace().collect::<Vec<_>>().join(" "));
                    qb.push(") THEN 1 ELSE 2 END, ");
                }
                Rank::Phrase => {
                    // Name matches first, wherever a word of the name starts
                    // with the phrase, as orrery ranks "Birdata" among the
                    // names matching "bird".
                    qb.push(
                        "CASE WHEN e.target IN (SELECT entity_id FROM entities_fts \
                         WHERE entities_fts MATCH ",
                    );
                    qb.push_bind(format!(
                        "{{title}} : ({})",
                        self.fts_term(PhraseMatch::Prefix)
                    ));
                    qb.push(") THEN 1 ELSE 2 END, ");
                }
                Rank::Requested(Sort::Phrase) => {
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

    /// How many projects and events match, the phrase matching as `how`
    /// says.
    async fn count(&self, pool: &SqlitePool, how: PhraseMatch) -> Result<u32, Error> {
        let now = TimeString::now();
        let mut qb = QueryBuilder::new("SELECT COUNT(*)");
        Self::push_from(&mut qb);
        self.push_conditions(&mut qb, how, &now);
        let count: i64 = qb.build_query_scalar().fetch_one(pool).await?;
        Ok(u32::try_from(count).unwrap_or(u32::MAX))
    }

    /// The projects and events matching, the phrase matching as `how` says,
    /// in the finder's order: `limit` of them from `offset` on.
    async fn hits(
        &self,
        pool: &SqlitePool,
        how: PhraseMatch,
        limit: u32,
        offset: u32,
    ) -> Result<Vec<Hit>, Error> {
        let now = TimeString::now();
        let mut qb = QueryBuilder::new("");
        if self.ranks_by_joins() {
            push_joined(&mut qb);
        }
        qb.push("SELECT e.kind, e.target, e.slug, COALESCE(p.name, ev.name, '')");
        Self::push_from(&mut qb);
        self.push_conditions(&mut qb, how, &now);
        self.push_order(&mut qb, &now);
        qb.push(" LIMIT ");
        qb.push_bind(i64::from(limit));
        qb.push(" OFFSET ");
        qb.push_bind(i64::from(offset));

        let rows: Vec<(String, String, String, String)> =
            qb.build_query_as().fetch_all(pool).await?;
        Ok(rows
            .into_iter()
            .filter_map(|(kind, target, slug, name)| {
                Some(Hit {
                    kind: HitKind::of_entity(&kind)?,
                    target,
                    slug,
                    name,
                })
            })
            .collect())
    }

    /// Page `page` of the results, `size` to a page, as the caller pages
    /// them. The phrase is matched as
    /// whole words unless that finds nothing at all, when it is taken as the
    /// start of a word, so that "pollin" still finds the pollinator projects.
    pub async fn page(&self, page: u32, size: u32) -> Result<FinderPage, Error> {
        self.prepare().await?;
        self.page_in(db(), page, size).await
    }

    /// [`FinderQuery::page`] in the database `pool`, reading whatever its
    /// caches hold ([`FinderQuery::prepare`]).
    async fn page_in(&self, pool: &SqlitePool, page: u32, size: u32) -> Result<FinderPage, Error> {
        let page = page.max(1);

        let mut how = PhraseMatch::WholeWord;
        let mut total = self.count(pool, how).await?;
        if total == 0 && self.has_phrase() {
            how = PhraseMatch::Prefix;
            total = self.count(pool, how).await?;
        }

        let hits = self
            .hits(pool, how, size, (page - 1).saturating_mul(size))
            .await?;
        Ok(FinderPage { hits, total, page })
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
        .hits(db(), PhraseMatch::WholeWord, limit, 0)
        .await
    }
}

/// How the finder's phrase is read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PhraseStyle {
    /// As one phrase, its words in order: the finders.
    Phrase,

    /// Word by word, every word having to appear: the concierge, which gives
    /// keywords rather than a phrase.
    AllWords,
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

/// Narrow to the events (`ev`) whose words have `phrase`, read as `style`
/// says, matching as `how` says: the Project Finder's events, and the Event
/// Finder's, are matched alike.
pub fn push_event_phrase(
    qb: &mut QueryBuilder<Sqlite>,
    phrase: &str,
    style: PhraseStyle,
    how: PhraseMatch,
) {
    qb.push(" AND ev.event_id IN (SELECT entity_id FROM entities_fts WHERE entities_fts MATCH ");
    qb.push_bind(fts_term(phrase, style, how));
    qb.push(")");
}

/// `phrase` as an FTS5 query, read as `style` says, matching as `how` says.
/// A phrase finds what any phrase taken as it is in ([`super::synonyms`]).
fn fts_term(phrase: &str, style: PhraseStyle, how: PhraseMatch) -> String {
    let words: Vec<&str> = phrase.split_whitespace().collect();

    match style {
        PhraseStyle::Phrase => either(
            super::synonyms::phrases_for(&words.join(" "))
                .iter()
                .map(|phrase| fts_phrase(phrase, how)),
        ),
        PhraseStyle::AllWords => words
            .iter()
            .map(|word| fts_phrase(word, how))
            .collect::<Vec<_>>()
            .join(" AND "),
    }
}

/// An FTS5 query matching any of `alternatives`.
pub(super) fn either(alternatives: impl Iterator<Item = String>) -> String {
    let alternatives: Vec<String> = alternatives.collect();
    match alternatives.as_slice() {
        [one] => one.clone(),
        _ => format!("({})", alternatives.join(" OR ")),
    }
}

/// `text` as an FTS5 string, which FTS5 takes literally: it is always
/// bound, so it can't inject SQL, but unquoted its `"`, `*`, `:`, `(` and
/// words like `OR` would be FTS5 operators.
fn fts_string(text: &str) -> String {
    format!("\"{}\"", text.replace('"', "\"\""))
}

/// The words of `phrase`, in order, as an FTS5 query matching as `how` says,
/// a plural or singular last word alike, as orrery's `phrase_stem` does.
fn fts_phrase(phrase: &str, how: PhraseMatch) -> String {
    let singular = phrase
        .strip_suffix('s')
        .filter(|singular| !singular.is_empty())
        .unwrap_or(phrase);

    match how {
        PhraseMatch::WholeWord => format!(
            "({} OR {})",
            fts_string(singular),
            fts_string(&format!("{singular}s"))
        ),
        PhraseMatch::Prefix => format!("{}*", fts_string(singular)),
    }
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
    let Catalogue {
        row,
        id,
        regions,
        regions_owner,
        ..
    } = catalogue;
    let in_usa = format!(
        "{id} IN (SELECT c.{regions_owner} FROM {regions} c \
         JOIN regions r ON r.region_id = c.region_id WHERE r.name = '{USA_REGION}')"
    );

    match filter {
        Filter::WithinUsa => qb.push(format!(" AND ({in_usa} OR {row}.location_type = ")),
        Filter::OutsideUsa => qb.push(format!(
            " AND ((({row}.regions IS NOT NULL OR {row}.point IS NOT NULL) AND NOT {in_usa}) \
             OR {row}.location_type = "
        )),
        _ => return,
    };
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

/// Push SQL true when the footprint of `table` lies in the box around
/// `state`: its point within the box, or its area reaching into it. Exact
/// tests against the box, so that a sloppy or antimeridian-wide bounding box
/// can't pull in a region that doesn't reach the state.
pub(super) fn push_in_state(qb: &mut QueryBuilder<Sqlite>, table: Located, state: &UsState) {
    let t = table.alias();
    let bbox = state.bbox;
    let push_box = |qb: &mut QueryBuilder<Sqlite>| {
        qb.push("BuildMbr(");
        qb.push_bind(bbox.min_lon);
        qb.push(", ");
        qb.push_bind(bbox.min_lat);
        qb.push(", ");
        qb.push_bind(bbox.max_lon);
        qb.push(", ");
        qb.push_bind(bbox.max_lat);
        qb.push(", 4326)");
    };

    // Never NULL, which a geometry SpatiaLite can't test would make it, and
    // so `NOT` it would be too.
    qb.push(format!(
        "COALESCE((({t}.point IS NOT NULL AND ST_Within({t}.point, "
    ));
    push_box(qb);
    qb.push(format!(
        ") = 1) OR ({t}.regions IS NOT NULL AND ST_Intersects({t}.regions, "
    ));
    push_box(qb);
    qb.push(") = 1)), 0)");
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

/// Narrow to what's in the state ([`push_in_state`]), or can be joined from
/// anywhere, and so is in every state.
fn push_state_conditions(qb: &mut QueryBuilder<Sqlite>, state: &UsState) {
    qb.push(" AND (");
    for (index, table) in [Located::Project, Located::Event].into_iter().enumerate() {
        if index > 0 {
            qb.push(" OR ");
        }
        qb.push("(");
        push_in_state(qb, table, state);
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
/// for ranking a search of `state`: a point is as local as can be (0), an
/// area is its own size, and what's online or global, an area too wide to
/// measure, and anything with no footprint get [`SENTINEL_AREA`], to sort
/// after everything geographically specific. So does an event held outside
/// the state and listed because it can also be joined online, which orrery
/// ranks by its footprint, as local as one held in the state.
fn push_area(qb: &mut QueryBuilder<Sqlite>, state: &UsState) {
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
        push_in_state(qb, table, state);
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
/// id, read from [`JoinCounts`] as a `WITH` clause, for a query that ranks
/// by it ([`push_joins`]). It's made once, and SQLite indexes it for the
/// lookups, where reading the cached JSON row by row would parse it every
/// time.
fn push_joined(qb: &mut QueryBuilder<Sqlite>) {
    qb.push("WITH joined(target, joins) AS MATERIALIZED (SELECT key, value FROM json_each(");
    push_cached_value(qb, &JoinCounts);
    qb.push(")) ");
}

/// Push how many people have joined the result, from the `joined` table
/// ([`push_joined`]); none when it's not there, or nothing is cached.
fn push_joins(qb: &mut QueryBuilder<Sqlite>) {
    qb.push("COALESCE((SELECT j.joins FROM joined j WHERE j.target = e.target), 0)");
}

#[cfg(test)]
mod tests;
