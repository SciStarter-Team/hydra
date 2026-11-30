use crate::{
    choice::{ChoiceList, ChoiceValue},
    component::{Component, Head, NumberedPagination, StandardLayout},
    event::CardDate,
    form::QsQuery,
    local_time::{Clocks, TimeFormat, zoned_time},
    middleware::{
        analytics::{Device, Interaction},
        authorization::Authenticated,
    },
    project::{
        ProjectStatus,
        linked_platform::{push_zooniverse_affiliate_filter, zooniverse_affiliates},
        location::ANYWHERE,
        push_listing_rule,
    },
};
use anyhow::Error;
use common::{shared::db, timestring::TimeString};
use jiff::civil::Date;
use poem::{
    Endpoint, FromRequest, IntoResponse, Request, Response, Result, Route, get, handler,
    session::Session,
    web::{Query, Redirect},
};
use sailfish::TemplateOnce;
use serde::Deserialize;
use std::collections::HashMap;

pub mod legacy_api;
mod orrery;

/// A search result for public entity search
#[derive(Debug, Clone)]
pub struct SearchResult {
    pub slug: String,
    pub entity_type: String,
    pub title: String,
}

impl SearchResult {
    /// Canonical link for this result based on its entity type.
    pub fn link(&self) -> String {
        format!("{}{}", path_prefix_for(&self.entity_type), self.slug)
    }
}

/// Map an entity-type label to its URL path prefix. Accepts both the
/// stored kind name (`Project`/`Event`) and the autocomplete display
/// label, so it works for every search result type.
fn path_prefix_for(entity_type: &str) -> &'static str {
    match entity_type {
        "Project" => "/projects/",
        "Event" => "/events/",
        _ => "/",
    }
}

#[derive(Debug, Deserialize)]
pub struct SearchQuery {
    pub q: Option<String>,
}

fn deserialize_optional_f64<'de, D>(deserializer: D) -> Result<Option<f64>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let s: Option<String> = Option::deserialize(deserializer)?;
    match s {
        None => Ok(None),
        Some(s) if s.is_empty() => Ok(None),
        Some(s) => s.parse().map(Some).map_err(serde::de::Error::custom),
    }
}

/// The `kind[]` values the finder's entity-kind toggles submit.
pub(crate) const PROJECT_KIND: &str = "project";
pub(crate) const EVENT_KIND: &str = "event";

/// Submitted by a hidden field, so that a form with both toggles cleared says
/// so rather than looking like a form that was never filled in.
const NO_KIND: &str = "none";

/// The finder's "Only projects that..." filters.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum MiscFilter {
    HasClassroomMaterials,
    HasApp,
    IsAffiliate,
    ZooniverseAffiliate,
    UsaOnly,
    OutsideUsa,
    ExclusivelyOutdoors,
}

impl MiscFilter {
    /// Every filter, in the order the sidebar offers them.
    pub(crate) const ALL: [MiscFilter; 7] = [
        MiscFilter::HasClassroomMaterials,
        MiscFilter::HasApp,
        MiscFilter::IsAffiliate,
        MiscFilter::ZooniverseAffiliate,
        MiscFilter::UsaOnly,
        MiscFilter::OutsideUsa,
        MiscFilter::ExclusivelyOutdoors,
    ];

    /// The `misc_filter[]` value that asks for this filter.
    pub(crate) fn param(self) -> &'static str {
        match self {
            MiscFilter::HasClassroomMaterials => "has_classroom_materials",
            MiscFilter::HasApp => "has_app",
            MiscFilter::IsAffiliate => "is_affiliate",
            MiscFilter::ZooniverseAffiliate => "zooniverse_affiliate",
            MiscFilter::UsaOnly => "usa_only",
            MiscFilter::OutsideUsa => "outside_usa",
            MiscFilter::ExclusivelyOutdoors => "exclusively_outdoors",
        }
    }

    /// How the sidebar finishes "Only projects that..." for this filter.
    pub(crate) fn label(self) -> &'static str {
        match self {
            MiscFilter::HasClassroomMaterials => "Have classroom materials",
            MiscFilter::HasApp => "Use a smartphone or tablet app",
            MiscFilter::IsAffiliate => "Are SciStarter affiliates",
            MiscFilter::ZooniverseAffiliate => "Are Zooniverse affiliates",
            MiscFilter::UsaOnly => "Are within the USA",
            MiscFilter::OutsideUsa => "Are outside the USA",
            MiscFilter::ExclusivelyOutdoors => "Exclusively outdoors",
        }
    }
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct FinderQuery {
    pub q: Option<String>,
    #[serde(default, deserialize_with = "deserialize_optional_f64")]
    pub lat: Option<f64>,
    #[serde(default, deserialize_with = "deserialize_optional_f64")]
    pub lng: Option<f64>,
    pub location_name: Option<String>,
    pub page: Option<u32>,
    pub location_type: Option<String>,
    #[serde(default)]
    pub topic: Vec<String>,
    #[serde(default)]
    pub audience: Vec<String>,
    #[serde(default)]
    pub activity: Vec<String>,
    pub show_completed: Option<String>,
    #[serde(default)]
    pub misc_filter: Vec<String>,

    /// Which kinds of entity to search, as the sidebar's toggles submit them:
    /// [`PROJECT_KIND`], [`EVENT_KIND`], and the hidden [`NO_KIND`] that lets a
    /// form say "neither" -- unchecked boxes submit nothing, so without it an
    /// empty list would be indistinguishable from an unfiltered `/finder`.
    #[serde(default)]
    pub kind: Vec<String>,

    /// The earliest and latest dates, `YYYY-MM-DD`, an event may run on.
    pub start: Option<String>,
    pub end: Option<String>,

    /// Include events that are over, the way `show_completed` includes
    /// projects that are.
    pub show_past: Option<String>,
}

/// What the finder's sidebar does with a filter only one kind of result
/// understands -- an age group, which no event records, or a date range, which
/// no project has instances for -- when the search covers both kinds.
///
/// The two answers are a policy choice, not a mechanism one, so the choice
/// lives here in one place: [`SingleKindFilters::CURRENT`] is what the site
/// serves, [`FinderQuery::as_offered`] applies it to the search, and the
/// sidebar's form carries [`SingleKindFilters::form_class`] so that
/// `static/css/pages/finder.css` shows exactly the fields that are in force.
/// Changing the one constant moves all three.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SingleKindFilters {
    /// Held back until its own kind is the whole search. Results then answer
    /// every filter on display, at the price of a plainer sidebar whenever
    /// both kinds are searched.
    HeldBack,

    /// Offered whenever its kind is in the search, marked with the kind it
    /// narrows. The full sidebar is always to hand, at the price of results
    /// where one kind has been narrowed and the other has not.
    ///
    /// Allowed dead: this is the arm of a compile-time switch, so whichever
    /// one [`SingleKindFilters::CURRENT`] does not name is never constructed
    /// outside the tests. Drop the attribute if `CURRENT` comes to name this
    /// one -- the other will need it instead.
    #[allow(dead_code)]
    Marked,
}

impl SingleKindFilters {
    /// What the finder does today.
    pub(crate) const CURRENT: SingleKindFilters = SingleKindFilters::HeldBack;

    /// The class the sidebar's form carries under this policy, which is how
    /// the stylesheet follows it.
    pub(crate) fn form_class(self) -> &'static str {
        match self {
            SingleKindFilters::HeldBack => "",
            SingleKindFilters::Marked => "marks-single-kind",
        }
    }
}

impl FinderQuery {
    /// A search for projects alone, for a link into the finder: narrow it with
    /// the `with_*` methods and link to [`Self::url`].
    ///
    /// Activities and the miscellaneous filters narrow projects only, and the
    /// finder sets them aside when events are searched too, so a link that
    /// names one of them has to search projects alone.
    pub(crate) fn projects() -> Self {
        FinderQuery {
            kind: vec![PROJECT_KIND.to_string()],
            ..Default::default()
        }
    }

    /// Narrowed to what matches the words in `text`.
    pub(crate) fn with_text(mut self, text: &str) -> Self {
        self.q = Some(text.to_string());
        self
    }

    /// Narrowed to the topic `topic`.
    pub(crate) fn with_topic(mut self, topic: &str) -> Self {
        self.topic.push(topic.to_string());
        self
    }

    /// Narrowed to the age group `audience`.
    pub(crate) fn with_audience(mut self, audience: &str) -> Self {
        self.audience.push(audience.to_string());
        self
    }

    /// Narrowed to the kind of activity `activity`.
    pub(crate) fn with_activity(mut self, activity: &str) -> Self {
        self.activity.push(activity.to_string());
        self
    }

    /// Narrowed by `filter`.
    pub(crate) fn with_misc_filter(mut self, filter: MiscFilter) -> Self {
        self.misc_filter.push(filter.param().to_string());
        self
    }

    /// Whether the search asks for `filter`.
    pub(crate) fn has_misc_filter(&self, filter: MiscFilter) -> bool {
        self.misc_filter.iter().any(|v| v == filter.param())
    }

    /// The `/finder` URL that runs this search.
    pub(crate) fn url(&self) -> String {
        let params = self.to_query_string();

        if params.is_empty() {
            "/finder".to_string()
        } else {
            format!("/finder?{params}")
        }
    }

    /// The query as the finder's sidebar offers it for a search of `kinds`.
    ///
    /// Whatever the sidebar does not offer must not narrow anything either, or
    /// the results would be answering a question the page has stopped asking.
    /// Dropping it here is what makes the two agree, under either
    /// [`SingleKindFilters`] policy. The value itself stays in the query
    /// string, so a filter set aside comes back into force with the search
    /// that offers it.
    ///
    /// This is the sidebar's rule, applied where the sidebar's query arrives.
    /// The concierge asks for what it means and gets it.
    pub(crate) fn as_offered(
        &self,
        kinds: SearchKinds,
        single_kind: SingleKindFilters,
    ) -> FinderQuery {
        let (projects, events) = match single_kind {
            SingleKindFilters::HeldBack => (
                kinds == SearchKinds::ProjectsOnly,
                kinds == SearchKinds::EventsOnly,
            ),
            SingleKindFilters::Marked => (kinds.projects(), kinds.events()),
        };

        let mut offered = self.clone();

        if !projects {
            offered.set_aside_project_filters();
        }

        if !events {
            offered.start = None;
            offered.end = None;
            offered.show_past = None;
        }

        offered
    }

    /// Whether the search narrows projects in a way that has no meaning for
    /// events, so that only a search of projects alone is sure to honour it.
    ///
    /// Names the same fields as [`Self::set_aside_project_filters`].
    pub(crate) fn narrows_projects_only(&self) -> bool {
        !self.activity.is_empty() || !self.misc_filter.is_empty() || self.show_completed.is_some()
    }

    /// Drop what narrows projects alone. Names the same fields as
    /// [`Self::narrows_projects_only`].
    fn set_aside_project_filters(&mut self) {
        self.activity.clear();
        self.misc_filter.clear();
        self.show_completed = None;
    }

    /// The finder's own query string for this search, without `page`:
    /// everything a link needs to run it again. The pagination links and the
    /// concierge's links into the finder both go through here, so a filter
    /// can only be left out of a link in one place.
    pub(crate) fn to_query_string(&self) -> String {
        let mut params = Vec::new();

        if let Some(q) = self.q.as_deref().filter(|q| !q.is_empty()) {
            params.push(format!("q={}", urlencoding::encode(q)));
        }

        if let (Some(lat), Some(lng)) = (self.lat, self.lng) {
            params.push(format!("lat={lat}"));
            params.push(format!("lng={lng}"));
        }

        if let Some(name) = self
            .location_name
            .as_deref()
            .filter(|name| !name.is_empty())
        {
            params.push(format!("location_name={}", urlencoding::encode(name)));
        }

        if let Some(location_type) = self
            .location_type
            .as_deref()
            .filter(|location_type| *location_type != "either")
        {
            params.push(format!("location_type={location_type}"));
        }

        for (name, values) in [
            ("topic", &self.topic),
            ("audience", &self.audience),
            ("activity", &self.activity),
            ("misc_filter", &self.misc_filter),
        ] {
            for value in values {
                params.push(format!("{name}[]={}", urlencoding::encode(value)));
            }
        }

        if self.show_completed.is_some() {
            params.push("show_completed=on".to_string());
        }

        if self.show_past.is_some() {
            params.push("show_past=on".to_string());
        }

        if let Some(start) = parse_date(&self.start) {
            params.push(format!("start={start}"));
        }

        if let Some(end) = parse_date(&self.end) {
            params.push(format!("end={end}"));
        }

        // Both kinds is what a link with no kinds at all already means.
        let kinds = SearchKinds::from_query(self);
        if !matches!(kinds, SearchKinds::Both) {
            for kind in kinds.as_params() {
                params.push(format!("kind[]={kind}"));
            }
        }

        params.join("&")
    }
}

#[derive(Debug, TemplateOnce)]
#[template(path = "search/autocomplete_results.stpl.html")]
pub struct SearchAutocompleteResults {
    pub results: Vec<SearchResult>,
}

/// Build a safe FTS5 prefix-match query from raw user input.
///
/// The result is always passed as a bind parameter to `MATCH`, so it cannot
/// inject SQL. It is, however, interpreted as an FTS5 *query expression*, in
/// which `"`, `*`, `:`, `(`, and words like `OR`/`NEAR` are operators. Passing
/// raw user text lets a user inject those operators (causing query errors / mild
/// DoS or altering matching). Wrapping the text in a double-quoted string
/// (escaping embedded quotes) and appending `*` treats it as a literal prefix
/// search — a quoted string followed by `*` is a valid FTS5 prefix token.
pub fn fts5_prefix_query(input: &str) -> String {
    let escaped = input.trim().replace('"', "\"\"");
    format!("\"{}\"*", escaped)
}

/// Build a safe FTS5 query matching every word of the input as its own
/// prefix token (space-separated terms are an implicit AND in FTS5). Looser
/// than [`fts5_prefix_query`]'s exact-phrase match: "bird migration" matches
/// any document containing both a "bird"-prefixed and a "migration"-prefixed
/// word, in any order. Each word gets the same quote-escaping treatment, so
/// the same injection-safety argument applies.
pub fn fts5_all_words_query(input: &str) -> String {
    input
        .split_whitespace()
        .map(|word| format!("\"{}\"*", word.replace('"', "\"\"")))
        .collect::<Vec<_>>()
        .join(" ")
}

/// Whether an `entities_fts` match is in the entity's name: bm25 counting only
/// the title column is negative exactly when the title matched. Name matches
/// rank ahead of matches found only in the rest of the text, as on orrery.
const FTS_TITLE_MATCH: &str = "(bm25(entities_fts, 0.0, 0.0, 0.0, 1.0, 0.0) < 0.0)";

/// The relevance of an `entities_fts` match, lower being better: bm25 with the
/// title weighted ten times the summary, which holds far more text.
const FTS_RELEVANCE: &str = "bm25(entities_fts, 0.0, 0.0, 0.0, 10.0, 1.0)";

/// Push the `title_match` and `relevance` columns that end each text-matched
/// subquery of a finder search, for the outer query to order by.
fn push_text_relevance(qb: &mut sqlx::QueryBuilder<sqlx::Sqlite>) {
    qb.push(format!(
        ", {FTS_TITLE_MATCH} AS title_match, {FTS_RELEVANCE} AS relevance"
    ));
}

/// How free-text input is turned into an FTS5 query expression.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FtsTermStyle {
    /// The whole input as one exact phrase prefix — the `/finder` behavior.
    Phrase,
    /// Every word as an independent prefix term, AND-ed. Used by the
    /// concierge, where the model supplies keyword lists rather than
    /// phrases.
    AllWords,
}

impl FtsTermStyle {
    fn term_for(self, input: &str) -> String {
        match self {
            FtsTermStyle::Phrase => fts5_prefix_query(input),
            FtsTermStyle::AllWords => fts5_all_words_query(input),
        }
    }
}

/// Which entity kinds a finder search covers. The finder's sidebar has a
/// toggle per kind, and the concierge narrows to one kind when the visitor
/// asks specifically for projects or for events.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SearchKinds {
    Both,
    ProjectsOnly,
    EventsOnly,
    Neither,
}

impl SearchKinds {
    /// The kinds a finder query asks for. No `kind[]` at all -- a bare
    /// `/finder`, or a link written before the toggles existed -- means both.
    pub(crate) fn from_query(query: &FinderQuery) -> Self {
        if query.kind.is_empty() {
            return SearchKinds::Both;
        }

        let projects = query.kind.iter().any(|kind| kind == PROJECT_KIND);
        let events = query.kind.iter().any(|kind| kind == EVENT_KIND);

        match (projects, events) {
            (true, true) => SearchKinds::Both,
            (true, false) => SearchKinds::ProjectsOnly,
            (false, true) => SearchKinds::EventsOnly,
            (false, false) => SearchKinds::Neither,
        }
    }

    /// The `kind[]` values that ask for exactly these kinds, which is how a
    /// link or a log line records them.
    pub(crate) fn as_params(self) -> &'static [&'static str] {
        match self {
            SearchKinds::Both => &[PROJECT_KIND, EVENT_KIND],
            SearchKinds::ProjectsOnly => &[PROJECT_KIND],
            SearchKinds::EventsOnly => &[EVENT_KIND],
            SearchKinds::Neither => &[NO_KIND],
        }
    }

    fn projects(self) -> bool {
        matches!(self, SearchKinds::Both | SearchKinds::ProjectsOnly)
    }

    fn events(self) -> bool {
        matches!(self, SearchKinds::Both | SearchKinds::EventsOnly)
    }
}

/// Search published entities using FTS
pub async fn search_entities(query: &str) -> Result<Vec<SearchResult>, Error> {
    let query = query.trim();
    if query.is_empty() {
        return Ok(Vec::new());
    }

    // Use FTS5 MATCH with prefix search
    let search_term = fts5_prefix_query(query);

    // This selects columns directly from an FTS5 virtual table. The compile-time
    // `query!` macro cannot describe FTS5 virtual-table columns under sqlx 0.9
    // (the describe path recurses without terminating), so use the runtime
    // builder with an explicit row type instead.
    #[derive(sqlx::FromRow)]
    struct EntityFtsRow {
        slug: Option<String>,
        entity_type: Option<String>,
        title: Option<String>,
    }

    let mut qb: sqlx::QueryBuilder<sqlx::Sqlite> = sqlx::QueryBuilder::new(
        "SELECT f.slug, f.entity_type, f.title \
         FROM entities_fts f \
         JOIN entities e ON f.slug = e.slug \
         WHERE entities_fts MATCH ",
    );
    qb.push_bind(search_term);
    qb.push(format!(
        " AND e.publish = 1 ORDER BY {FTS_TITLE_MATCH} DESC, {FTS_RELEVANCE} LIMIT 20"
    ));

    let rows = qb.build_query_as::<EntityFtsRow>().fetch_all(db()).await?;

    let results = rows
        .into_iter()
        .filter_map(|row| {
            let entity_type = row.entity_type?;
            let display_type = match entity_type.to_lowercase().as_str() {
                "project" => "Project",
                "event" => "Event",
                _ => "Page",
            };
            Some(SearchResult {
                slug: row.slug?,
                entity_type: display_type.to_string(),
                title: row.title?,
            })
        })
        .collect();

    Ok(results)
}

pub fn routes() -> impl Endpoint {
    Route::new().at("/autocomplete", get(handle_search_autocomplete))
}

#[handler]
async fn handle_search_autocomplete(Query(query): Query<SearchQuery>) -> Result<Response> {
    let search_term = query.q.as_deref().unwrap_or("");

    let results = search_entities(search_term).await.map_err(|e| {
        tracing::error!("Search error: {}", e);
        poem::Error::from_string(e.to_string(), poem::http::StatusCode::INTERNAL_SERVER_ERROR)
    })?;

    let template = SearchAutocompleteResults { results };

    let html = template.render_once().map_err(|e| {
        poem::Error::from_string(e.to_string(), poem::http::StatusCode::INTERNAL_SERVER_ERROR)
    })?;

    Ok(Response::builder().content_type("text/html").body(html))
}

// --- Finder page ---

#[derive(Debug, Clone)]
pub struct FinderResult {
    pub slug: String,
    pub entity_type: String,
    pub title: String,
    pub location_display: String,
    pub image: String,
    pub description_snippet: String,
    pub distance_km: Option<f64>,
    pub goal: String,
    pub task: String,
    pub event_begin: Option<String>,
    pub is_completed: bool,
    pub geo_json: Option<String>,
    /// The group an event is limited to; empty when it's open to everyone,
    /// and always for projects.
    pub limited_to: String,
}

impl FinderResult {
    /// Canonical link for this result based on its entity type.
    pub fn link(&self) -> String {
        format!("{}{}", path_prefix_for(&self.entity_type), self.slug)
    }

    pub fn distance_mi(&self) -> Option<f64> {
        self.distance_km.map(|km| km * 0.621371)
    }

    /// When the event begins, as `format` writes it on the clocks of its
    /// venue's `zone`, or the viewer's when it has none.
    pub fn event_date_html(&self, format: TimeFormat, zone: Option<&jiff::tz::TimeZone>) -> String {
        zoned_time(
            self.event_begin.as_deref().unwrap_or(""),
            format,
            Clocks::of(zone),
        )
    }
}

/// What the event cards among a listing's results tell of their events'
/// dates beyond the date each result carries, by slug.
#[derive(Debug, Default)]
pub struct EventCardDates {
    /// The time zones of the events' venues, which their dates are told in;
    /// an event without a venue has none.
    zones: HashMap<String, jiff::tz::TimeZone>,
    /// When each event next begins ([`crate::event::next_begins`]); an event
    /// with no date to come has none.
    next_begins: HashMap<String, TimeString>,
}

impl EventCardDates {
    /// Those of the events among `results`.
    pub async fn of(results: &[FinderResult]) -> Result<Self, Error> {
        let slugs: Vec<&str> = results
            .iter()
            .filter(|result| result.entity_type == "Event")
            .map(|result| result.slug.as_str())
            .collect();
        if slugs.is_empty() {
            return Ok(Self::default());
        }
        let mut qb: sqlx::QueryBuilder<sqlx::Sqlite> = sqlx::QueryBuilder::new(
            "SELECT e.slug, e.target FROM entities e WHERE e.kind = 'Event' AND e.slug IN (",
        );
        let mut separated = qb.separated(", ");
        for slug in slugs {
            separated.push_bind(slug);
        }
        qb.push(")");
        let targets = qb
            .build_query_as::<(String, String)>()
            .fetch_all(db())
            .await?;
        let event_ids = targets.iter().map(|(_, target)| target.as_str());
        let mut zones = crate::event::zone::of_events(event_ids.clone()).await?;
        let mut next_begins = crate::event::next_begins(db(), event_ids).await?;

        let mut dates = Self::default();
        for (slug, target) in targets {
            if let Some(zone) = zones.remove(&target) {
                dates.zones.insert(slug.clone(), zone);
            }
            if let Some(begin) = next_begins.remove(&target) {
                dates.next_begins.insert(slug, begin);
            }
        }
        Ok(dates)
    }

    /// The time zone of the venue of the event `slug`, if it has one.
    pub fn zone(&self, slug: &str) -> Option<&jiff::tz::TimeZone> {
        self.zones.get(slug)
    }

    /// The banner over the image of the card of the event `slug`
    /// ([`crate::event::date_banner`]).
    pub fn banner(&self, slug: &str, card: crate::event::CardDate) -> String {
        crate::event::date_banner(
            self.next_begins.get(slug).map(|begin| &**begin),
            self.zone(slug),
            card,
        )
    }
}

#[derive(TemplateOnce)]
#[template(path = "pages/finder.stpl.html")]
struct FinderPage {
    head: <Head as Component>::Prepared,
    layout: <StandardLayout<FinderContent> as Component>::Prepared,
}

#[derive(TemplateOnce)]
#[template(path = "pages/finder_content.stpl.html")]
struct FinderContent {
    results: Vec<FinderResult>,
    /// What the event cards tell of their events' dates, by slug.
    event_dates: EventCardDates,
    query: String,
    location_name: String,
    lat: String,
    lng: String,
    geosearch_key: String,
    pagination: Option<NumberedPagination>,
    // Filter options
    available_topics: Vec<String>,
    available_audiences: Vec<String>,
    available_activities: Vec<String>,
    // Current filter state
    search_projects: bool,
    search_events: bool,

    /// Marks the form with the [`SingleKindFilters`] policy the stylesheet
    /// has to follow.
    single_kind_class: &'static str,
    location_type: String,
    selected_topics: Vec<String>,
    selected_audiences: Vec<String>,
    selected_activities: Vec<String>,
    show_completed: bool,
    show_past: bool,
    event_start: String,
    event_end: String,
    selected_misc_filters: Vec<MiscFilter>,
}

/// The finder URL for `page` of the search `filter_params` describes.
fn finder_page_href(filter_params: &str, page: u32) -> String {
    if filter_params.is_empty() {
        format!("/finder?page={page}")
    } else {
        format!("/finder?page={page}&{filter_params}")
    }
}

const FINDER_PER_PAGE: u32 = 24;

/// Which page of a finder search to fetch, and how many results a page holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ResultPage {
    /// Counting from 1.
    pub(crate) number: u32,
    pub(crate) size: u32,
}

impl ResultPage {
    /// Page `number` as the `/finder` page shows it.
    pub(crate) fn finder(number: u32) -> Self {
        ResultPage {
            number,
            size: FINDER_PER_PAGE,
        }
    }

    fn limit(self) -> i64 {
        self.size as i64
    }

    fn offset(self) -> i64 {
        (self.number.max(1) - 1) as i64 * self.size as i64
    }
}

/// The names of the topics, age groups and activities the finder offers:
/// those something picks, in list order.
pub(crate) async fn load_filter_options() -> Result<(Vec<String>, Vec<String>, Vec<String>), Error>
{
    let names = |values: Vec<ChoiceValue>| values.into_iter().map(|value| value.name).collect();

    Ok((
        names(ChoiceValue::in_use(ChoiceList::Topic).await?),
        names(ChoiceValue::in_use(ChoiceList::Audience).await?),
        names(ChoiceValue::in_use(ChoiceList::Activity).await?),
    ))
}

/// Narrow the results to those whose `id` column names a project or event
/// that picks one of the values of the list named `names`.
pub(crate) fn push_choice_filter(
    qb: &mut sqlx::QueryBuilder<sqlx::Sqlite>,
    id: &str,
    list: ChoiceList,
    names: &[String],
) {
    if names.is_empty() {
        return;
    }

    qb.push(format!(
        " AND {id} IN (SELECT target FROM choice_names WHERE list = "
    ));
    qb.push_bind(list);
    qb.push(" AND name IN (");
    let mut sep = qb.separated(", ");
    for name in names {
        sep.push_bind(name.clone());
    }
    qb.push("))");
}

/// Apply project-specific filters to a QueryBuilder
fn apply_project_filters<'a>(qb: &mut sqlx::QueryBuilder<sqlx::Sqlite>, query: &'a FinderQuery) {
    // Filter out bad geographic data: (0,0) points and swapped lat/lng
    qb.push(" AND NOT (p.point IS NOT NULL AND ST_X(p.point) = 0 AND ST_Y(p.point) = 0)");
    qb.push(" AND NOT (p.point IS NOT NULL AND ABS(ST_Y(p.point)) > 90)");

    let location_type = query.location_type.as_deref().unwrap_or("either");
    match location_type {
        "remote" => {
            qb.push(" AND p.entirely_online = 1");
        }
        "onsite" => {
            qb.push(" AND p.in_person = 1");
        }
        _ => {}
    }

    let statuses: &[ProjectStatus] = if query.show_completed.is_none() {
        qb.push(" AND (p.end IS NULL OR p.end = '' OR p.end >= datetime('now'))");
        &ProjectStatus::LISTED_BY_FINDER
    } else {
        &ProjectStatus::LISTED_WHEN_INACTIVE
    };
    push_listing_rule(qb, statuses);

    push_choice_filter(qb, "p.project_id", ChoiceList::Topic, &query.topic);
    push_choice_filter(qb, "p.project_id", ChoiceList::Audience, &query.audience);
    push_choice_filter(qb, "p.project_id", ChoiceList::Activity, &query.activity);

    for filter in MiscFilter::ALL {
        if !query.has_misc_filter(filter) {
            continue;
        }

        match filter {
            MiscFilter::HasClassroomMaterials => {
                qb.push(" AND p.classroom_materials != ''");
            }
            MiscFilter::HasApp => {
                qb.push(
                    " AND (p.mobile_app_url != '' OR p.mobile_app_url_android != '' OR p.mobile_app_url_ios != '')",
                );
            }
            MiscFilter::IsAffiliate => {
                qb.push(" AND p.is_affiliate = 1");
            }
            MiscFilter::ZooniverseAffiliate => push_zooniverse_affiliate_filter(qb),
            MiscFilter::UsaOnly => {
                qb.push(" AND p.country = 'United States'");
            }
            MiscFilter::OutsideUsa => {
                qb.push(" AND p.country != 'United States' AND p.country != ''");
            }
            MiscFilter::ExclusivelyOutdoors => {
                qb.push(" AND p.outdoors = 1 AND p.indoors = 0");
            }
        }
    }
}

/// The span of time an event has to touch to match a finder search.
///
/// A search that asks for no dates gets what has not finished yet, which is
/// what the finder shows by default. "Show past events" opens the window to
/// all of time, and a start date the searcher picked replaces the implicit
/// "from now on" floor.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct EventWindow {
    from: Option<EventWindowStart>,
    until: Option<Date>,
}

/// Where a window starts: on a date the searcher picked, or at whatever the
/// present moment is when the query runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum EventWindowStart {
    Now,
    On(Date),
}

impl EventWindow {
    fn from_query(query: &FinderQuery) -> Self {
        let from = match parse_date(&query.start) {
            Some(date) => Some(EventWindowStart::On(date)),
            None if query.show_past.is_some() => None,
            None => Some(EventWindowStart::Now),
        };

        EventWindow {
            from,
            until: parse_date(&query.end),
        }
    }

    /// Whether the window leaves anything out. An open window is no condition
    /// at all, which also lets an event that has no instances through.
    fn is_open(&self) -> bool {
        self.from.is_none() && self.until.is_none()
    }

    /// Push the conditions an `event_instances` row under `alias` must meet to
    /// fall inside the window, each introduced by its own ` AND `.
    fn push_conditions(&self, qb: &mut sqlx::QueryBuilder<sqlx::Sqlite>, alias: &str) {
        match self.from {
            // An instance that has begun and not yet ended is still going on,
            // so the window keeps it.
            Some(EventWindowStart::Now) => {
                crate::event::push_unfinished(qb, alias, TimeString::now());
            }
            Some(EventWindowStart::On(date)) => {
                qb.push(format!(" AND MAX({alias}.begin, {alias}.end) >= "));
                qb.push_bind(date.to_string());
            }
            None => {}
        }

        if let Some(until) = self.until {
            // Instants carry a time of day and the picked date does not, so
            // the last day asked for runs until the day after it begins.
            qb.push(format!(" AND {alias}.begin < "));
            qb.push_bind(until.tomorrow().unwrap_or(until).to_string());
        }
    }
}

/// A `YYYY-MM-DD` date field, as a date picker submits it. Anything else --
/// including the empty string an untouched picker sends -- is no date at all.
fn parse_date(value: &Option<String>) -> Option<Date> {
    Date::strptime("%Y-%m-%d", value.as_deref()?.trim()).ok()
}

/// Push the scalar subquery for the instance a result is dated and ranked by:
/// the first one inside `window`, or the event's first of all when the window
/// is open. Correlated on the `ev` alias the event subqueries all use.
fn push_selected_instance_begin(
    qb: &mut sqlx::QueryBuilder<sqlx::Sqlite>,
    window: &EventWindow,
    alias: &str,
) {
    qb.push(format!(
        "(SELECT {alias}.begin FROM event_instances {alias} WHERE {alias}.event_id = ev.event_id"
    ));
    window.push_conditions(qb, alias);
    qb.push(format!(" ORDER BY {alias}.begin LIMIT 1)"));
}

/// Push an event's share of `comparison_value` that comes from its date: ten
/// kilometres' worth of rank for every day until the instance the window
/// selected, and none at all for one already under way.
fn push_event_delay(qb: &mut sqlx::QueryBuilder<sqlx::Sqlite>, window: &EventWindow) {
    qb.push("COALESCE(MAX(0.0, julianday(");
    push_selected_instance_begin(qb, window, "ei2");
    qb.push(") - julianday('now')), 0.0) * 10.0");
}

/// Apply event-specific filters to a QueryBuilder
fn apply_event_filters<'a>(qb: &mut sqlx::QueryBuilder<sqlx::Sqlite>, query: &'a FinderQuery) {
    // Filter out bad geographic data: (0,0) points and swapped lat/lng
    qb.push(" AND NOT (ev.point IS NOT NULL AND ST_X(ev.point) = 0 AND ST_Y(ev.point) = 0)");
    qb.push(" AND NOT (ev.point IS NOT NULL AND ABS(ST_Y(ev.point)) > 90)");

    let location_type = query.location_type.as_deref().unwrap_or("either");
    match location_type {
        // Whatever can be joined online, a hybrid event among it.
        "remote" => {
            qb.push(" AND (ev.entirely_online = 1 OR ev.also_online = 1)");
        }
        // Whatever is held somewhere, a hybrid event among it.
        "onsite" => {
            qb.push(" AND ev.entirely_online = 0");
        }
        _ => {}
    }

    let window = EventWindow::from_query(query);
    if !window.is_open() {
        qb.push(" AND EXISTS (SELECT 1 FROM event_instances ei WHERE ei.event_id = ev.event_id");
        window.push_conditions(qb, "ei");
        qb.push(")");
    }

    push_choice_filter(qb, "ev.event_id", ChoiceList::Topic, &query.topic);
    push_choice_filter(qb, "ev.event_id", ChoiceList::Audience, &query.audience);
}

/// Convert a description stored in any supported format — Quill Delta JSON,
/// HTML, or Markdown — into plain text, stripping formatting and truncating to
/// `max_len` characters. Descriptions are increasingly stored as Delta, so
/// printing the raw string would show JSON; normalize to Delta and extract a
/// formatting-free excerpt instead. Shared by finder snippets and featured
/// cards so both render Delta descriptions identically.
pub(crate) fn description_excerpt(desc: &str, max_len: usize) -> String {
    match common::quill::to_delta(desc, None) {
        Ok(delta) => common::quill::delta_to_excerpt(&delta, max_len),
        Err(_) => {
            let trimmed = desc.trim();
            if trimmed.chars().count() > max_len {
                format!("{}...", trimmed.chars().take(max_len).collect::<String>())
            } else {
                trimmed.to_string()
            }
        }
    }
}

/// Finder card snippet: a ~200-character plain-text excerpt.
fn make_snippet(desc: &str) -> String {
    description_excerpt(desc, 200)
}

pub(crate) struct FinderSearchResult {
    pub(crate) results: Vec<FinderResult>,
    pub(crate) total: u32,
}

/// Count projects matching text search + filters
fn build_project_count_text<'a>(
    search_term: &'a str,
    fq: &'a FinderQuery,
) -> sqlx::QueryBuilder<sqlx::Sqlite> {
    let mut qb = sqlx::QueryBuilder::new(
        "SELECT COUNT(*) FROM entities_fts f JOIN entities e ON f.slug = e.slug JOIN projects p ON e.target = p.project_id WHERE e.kind = 'Project' AND entities_fts MATCH ",
    );
    qb.push_bind(search_term);
    qb.push(" AND e.publish = 1");
    apply_project_filters(&mut qb, fq);
    qb
}

/// Count events matching text search + filters
fn build_event_count_text<'a>(
    search_term: &'a str,
    fq: &'a FinderQuery,
) -> sqlx::QueryBuilder<sqlx::Sqlite> {
    let mut qb = sqlx::QueryBuilder::new(
        "SELECT COUNT(*) FROM entities_fts f JOIN entities e ON f.slug = e.slug JOIN events ev ON e.target = ev.event_id WHERE e.kind = 'Event' AND entities_fts MATCH ",
    );
    qb.push_bind(search_term);
    qb.push(" AND e.publish = 1");
    apply_event_filters(&mut qb, fq);
    qb
}

/// Search all published entities with no text or location filter, just pagination and sidebar filters
async fn search_all(
    fq: &FinderQuery,
    page: ResultPage,
    kinds: SearchKinds,
) -> Result<FinderSearchResult, Error> {
    let limit = page.limit();
    let offset = page.offset();
    let window = EventWindow::from_query(fq);

    // Count
    let proj_count: i64 = if kinds.projects() {
        let mut proj_qb: sqlx::QueryBuilder<sqlx::Sqlite> = sqlx::QueryBuilder::new(
            "SELECT COUNT(*) FROM entities e JOIN projects p ON e.target = p.project_id WHERE e.kind = 'Project' AND e.publish = 1",
        );
        apply_project_filters(&mut proj_qb, fq);
        proj_qb.build_query_scalar().fetch_one(db()).await?
    } else {
        0
    };

    let evt_count: i64 = if kinds.events() {
        let mut evt_qb: sqlx::QueryBuilder<sqlx::Sqlite> = sqlx::QueryBuilder::new(
            "SELECT COUNT(*) FROM entities e JOIN events ev ON e.target = ev.event_id WHERE e.kind = 'Event' AND e.publish = 1",
        );
        apply_event_filters(&mut evt_qb, fq);
        evt_qb.build_query_scalar().fetch_one(db()).await?
    } else {
        0
    };
    let total = (proj_count + evt_count) as u32;

    // Build UNION ALL query
    let mut qb: sqlx::QueryBuilder<sqlx::Sqlite> = sqlx::QueryBuilder::new("SELECT * FROM (");

    // Project subquery
    if kinds.projects() {
        qb.push(
            "SELECT e.slug, 'Project' AS entity_type, p.name AS title, p.description, p.image, \
             p.goal, p.task, p.status, '' AS limited_to, \
             CASE WHEN p.entirely_online = 1 THEN 'Online' \
                  WHEN p.city != '' AND p.state != '' THEN p.city || ', ' || p.state \
                  WHEN p.location_name != '' THEN p.location_name \
                  ELSE '' END AS location_display, \
             NULL AS event_begin, \
             CASE WHEN p.regions IS NOT NULL THEN AsGeoJSON(p.regions) \
                  WHEN p.point IS NOT NULL THEN AsGeoJSON(p.point) \
                  ELSE NULL END AS geo_json, \
             0.0 AS comparison_value \
             FROM entities e JOIN projects p ON e.target = p.project_id \
             WHERE e.kind = 'Project' AND e.publish = 1",
        );
        apply_project_filters(&mut qb, fq);
    }

    if kinds.projects() && kinds.events() {
        qb.push(" UNION ALL ");
    }

    // Event subquery
    if kinds.events() {
        qb.push(
            "SELECT e.slug, 'Event' AS entity_type, ev.name AS title, ev.description, ev.image, \
             '' AS goal, '' AS task, '' AS status, ev.limited_to, \
             CASE WHEN ev.entirely_online = 1 THEN 'Online' \
                  WHEN ev.city != '' AND ev.state != '' THEN ev.city || ', ' || ev.state \
                  WHEN ev.location_name != '' THEN ev.location_name \
                  ELSE '' END AS location_display, ",
        );
        push_selected_instance_begin(&mut qb, &window, "ei");
        qb.push(
            " AS event_begin, \
             CASE WHEN ev.regions IS NOT NULL THEN AsGeoJSON(ev.regions) \
                  WHEN ev.point IS NOT NULL THEN AsGeoJSON(ev.point) \
                  ELSE NULL END AS geo_json, ",
        );
        push_event_delay(&mut qb, &window);
        qb.push(
            " * 1.0 AS comparison_value \
             FROM entities e JOIN events ev ON e.target = ev.event_id \
             WHERE e.kind = 'Event' AND e.publish = 1",
        );
        apply_event_filters(&mut qb, fq);
    }

    qb.push(") ORDER BY comparison_value LIMIT ");
    qb.push_bind(limit);
    qb.push(" OFFSET ");
    qb.push_bind(offset);

    let rows = qb
        .build_query_as::<(
            String,         // slug
            String,         // entity_type
            String,         // title
            String,         // description
            String,         // image
            String,         // goal
            String,         // task
            String,         // status
            String,         // limited_to
            String,         // location_display
            Option<String>, // event_begin
            Option<String>, // geo_json
            f64,            // comparison_value
        )>()
        .fetch_all(db())
        .await?;

    let results = rows
        .into_iter()
        .map(|row| FinderResult {
            slug: row.0,
            entity_type: row.1,
            title: row.2,
            description_snippet: make_snippet(&row.3),
            image: row.4,
            goal: row.5,
            task: row.6,
            is_completed: row.7 == "Complete",
            limited_to: row.8,
            location_display: row.9,
            event_begin: row.10,
            distance_km: None,
            geo_json: row.11,
        })
        .collect();

    Ok(FinderSearchResult { results, total })
}

async fn search_text_only(
    fq: &FinderQuery,
    page: ResultPage,
    style: FtsTermStyle,
    kinds: SearchKinds,
) -> Result<FinderSearchResult, Error> {
    let q = fq.q.as_deref().unwrap_or("");
    let search_term = style.term_for(q);
    let limit = page.limit();
    let offset = page.offset();
    let window = EventWindow::from_query(fq);

    // Count
    let proj_count: i64 = if kinds.projects() {
        build_project_count_text(&search_term, fq)
            .build_query_scalar()
            .fetch_one(db())
            .await?
    } else {
        0
    };
    let evt_count: i64 = if kinds.events() {
        build_event_count_text(&search_term, fq)
            .build_query_scalar()
            .fetch_one(db())
            .await?
    } else {
        0
    };
    let total = (proj_count + evt_count) as u32;

    // Build UNION ALL query. Name matches come first; within them, events
    // rank by date as everywhere else; ties go to text relevance.
    let mut qb: sqlx::QueryBuilder<sqlx::Sqlite> = sqlx::QueryBuilder::new(
        "SELECT slug, entity_type, title, description, image, goal, task, status, limited_to, \
         location_display, event_begin, geo_json, comparison_value FROM (",
    );

    // Project subquery
    if kinds.projects() {
        qb.push(
            "SELECT f.slug, 'Project' AS entity_type, f.title, p.description, p.image, \
             p.goal, p.task, p.status, '' AS limited_to, \
             CASE WHEN p.entirely_online = 1 THEN 'Online' \
                  WHEN p.city != '' AND p.state != '' THEN p.city || ', ' || p.state \
                  WHEN p.location_name != '' THEN p.location_name \
                  ELSE '' END AS location_display, \
             NULL AS event_begin, \
             CASE WHEN p.regions IS NOT NULL THEN AsGeoJSON(p.regions) \
                  WHEN p.point IS NOT NULL THEN AsGeoJSON(p.point) \
                  ELSE NULL END AS geo_json, \
             0.0 AS comparison_value",
        );
        push_text_relevance(&mut qb);
        qb.push(
            " FROM entities_fts f \
             JOIN entities e ON f.slug = e.slug \
             JOIN projects p ON e.target = p.project_id \
             WHERE e.kind = 'Project' AND entities_fts MATCH",
        );
        qb.push_bind(search_term.clone());
        qb.push(" AND e.publish = 1");
        apply_project_filters(&mut qb, fq);
    }

    if kinds.projects() && kinds.events() {
        qb.push(" UNION ALL ");
    }

    // Event subquery
    if kinds.events() {
        qb.push(
            "SELECT f.slug, 'Event' AS entity_type, f.title, ev.description, ev.image, \
             '' AS goal, '' AS task, '' AS status, ev.limited_to, \
             CASE WHEN ev.entirely_online = 1 THEN 'Online' \
                  WHEN ev.city != '' AND ev.state != '' THEN ev.city || ', ' || ev.state \
                  WHEN ev.location_name != '' THEN ev.location_name \
                  ELSE '' END AS location_display, ",
        );
        push_selected_instance_begin(&mut qb, &window, "ei");
        qb.push(
            " AS event_begin, \
             CASE WHEN ev.regions IS NOT NULL THEN AsGeoJSON(ev.regions) \
                  WHEN ev.point IS NOT NULL THEN AsGeoJSON(ev.point) \
                  ELSE NULL END AS geo_json, ",
        );
        push_event_delay(&mut qb, &window);
        qb.push(" * 1.0 AS comparison_value");
        push_text_relevance(&mut qb);
        qb.push(
            " FROM entities_fts f \
             JOIN entities e ON f.slug = e.slug \
             JOIN events ev ON e.target = ev.event_id \
             WHERE e.kind = 'Event' AND entities_fts MATCH ",
        );
        qb.push_bind(search_term.clone());
        qb.push(" AND e.publish = 1");
        apply_event_filters(&mut qb, fq);
    }

    qb.push(") ORDER BY title_match DESC, comparison_value, relevance LIMIT ");
    qb.push_bind(limit);
    qb.push(" OFFSET ");
    qb.push_bind(offset);

    let rows = qb
        .build_query_as::<(
            String,         // slug
            String,         // entity_type
            Option<String>, // title
            String,         // description
            String,         // image
            String,         // goal
            String,         // task
            String,         // status
            String,         // limited_to
            String,         // location_display
            Option<String>, // event_begin
            Option<String>, // geo_json
            f64,            // comparison_value
        )>()
        .fetch_all(db())
        .await?;

    let results = rows
        .into_iter()
        .map(|row| FinderResult {
            slug: row.0,
            entity_type: row.1,
            title: row.2.unwrap_or_default(),
            description_snippet: make_snippet(&row.3),
            image: row.4,
            goal: row.5,
            task: row.6,
            is_completed: row.7 == "Complete",
            limited_to: row.8,
            location_display: row.9,
            event_begin: row.10,
            distance_km: None,
            geo_json: row.11,
        })
        .collect();

    Ok(FinderSearchResult { results, total })
}

async fn search_with_location(
    fq: &FinderQuery,
    lat: f64,
    lng: f64,
    page: ResultPage,
    style: FtsTermStyle,
    kinds: SearchKinds,
) -> Result<FinderSearchResult, Error> {
    let q = fq.q.as_deref().unwrap_or("");
    let search_term = style.term_for(q);

    // Count
    let proj_count: i64 = if kinds.projects() {
        build_project_count_text(&search_term, fq)
            .build_query_scalar()
            .fetch_one(db())
            .await?
    } else {
        0
    };
    let evt_count: i64 = if kinds.events() {
        build_event_count_text(&search_term, fq)
            .build_query_scalar()
            .fetch_one(db())
            .await?
    } else {
        0
    };
    let total = (proj_count + evt_count) as u32;

    let limit = page.limit();
    let offset = page.offset();
    let window = EventWindow::from_query(fq);

    // Build UNION ALL with spatial columns. Distance ranks first, as the
    // visitor asked for nearby results; name matches break its ties (online
    // projects all count as 200 km away), then text relevance.
    let mut qb: sqlx::QueryBuilder<sqlx::Sqlite> = sqlx::QueryBuilder::new(
        "SELECT slug, entity_type, title, description, image, goal, task, status, limited_to, \
         location_display, event_begin, distance_km, geo_json, comparison_value FROM (",
    );

    // Project subquery
    if kinds.projects() {
        qb.push(
            "SELECT f.slug, 'Project' AS entity_type, f.title, p.description, p.image, \
         p.goal, p.task, p.status, '' AS limited_to, \
         CASE WHEN p.entirely_online = 1 THEN 'Online' \
              WHEN p.city != '' AND p.state != '' THEN p.city || ', ' || p.state \
              WHEN p.location_name != '' THEN p.location_name \
              ELSE '' END AS location_display, \
         NULL AS event_begin, ",
        );
        push_distance_km(&mut qb, LocatedTable::Projects, lat, lng);
        qb.push(
            ", \
         CASE WHEN p.regions IS NOT NULL THEN AsGeoJSON(p.regions) \
              WHEN p.point IS NOT NULL THEN AsGeoJSON(p.point) \
              ELSE NULL END AS geo_json, ",
        );
        push_project_comparison(&mut qb, lat, lng);
        push_text_relevance(&mut qb);
        qb.push(
            " \
         FROM entities_fts f \
         JOIN entities e ON f.slug = e.slug \
         JOIN projects p ON e.target = p.project_id \
         WHERE e.kind = 'Project' AND entities_fts MATCH ",
        );
        qb.push_bind(search_term.clone());
        qb.push(" AND e.publish = 1");
        apply_project_filters(&mut qb, fq);
    }

    if kinds.projects() && kinds.events() {
        qb.push(" UNION ALL ");
    }

    // Event subquery
    if kinds.events() {
        qb.push(
            "SELECT f.slug, 'Event' AS entity_type, f.title, ev.description, ev.image, \
         '' AS goal, '' AS task, '' AS status, ev.limited_to, \
         CASE WHEN ev.entirely_online = 1 THEN 'Online' \
              WHEN ev.city != '' AND ev.state != '' THEN ev.city || ', ' || ev.state \
              WHEN ev.location_name != '' THEN ev.location_name \
              ELSE '' END AS location_display, ",
        );
        push_selected_instance_begin(&mut qb, &window, "ei");
        qb.push(" AS event_begin, ");
        push_distance_km(&mut qb, LocatedTable::Events, lat, lng);
        qb.push(
            ", \
         CASE WHEN ev.regions IS NOT NULL THEN AsGeoJSON(ev.regions) \
              WHEN ev.point IS NOT NULL THEN AsGeoJSON(ev.point) \
              ELSE NULL END AS geo_json, ",
        );
        push_event_comparison(&mut qb, lat, lng, &window);
        push_text_relevance(&mut qb);
        qb.push(
            " \
         FROM entities_fts f \
         JOIN entities e ON f.slug = e.slug \
         JOIN events ev ON e.target = ev.event_id \
         WHERE e.kind = 'Event' AND entities_fts MATCH",
        );
        qb.push_bind(search_term.clone());
        qb.push(" AND e.publish = 1");
        apply_event_filters(&mut qb, fq);
    }

    qb.push(") ORDER BY comparison_value, title_match DESC, relevance LIMIT ");
    qb.push_bind(limit);
    qb.push(" OFFSET ");
    qb.push_bind(offset);

    let rows = qb
        .build_query_as::<(
            String,         // slug
            String,         // entity_type
            Option<String>, // title
            String,         // description
            String,         // image
            String,         // goal
            String,         // task
            String,         // status
            String,         // limited_to
            String,         // location_display
            Option<String>, // event_begin
            Option<f64>,    // distance_km
            Option<String>, // geo_json
            f64,            // comparison_value
        )>()
        .fetch_all(db())
        .await?;

    let results = rows
        .into_iter()
        .map(|row| FinderResult {
            slug: row.0,
            entity_type: row.1,
            title: row.2.unwrap_or_default(),
            description_snippet: make_snippet(&row.3),
            image: row.4,
            goal: row.5,
            task: row.6,
            is_completed: row.7 == "Complete",
            limited_to: row.8,
            location_display: row.9,
            event_begin: row.10,
            distance_km: row.11,
            geo_json: row.12,
        })
        .collect();

    Ok(FinderSearchResult { results, total })
}

/// Count projects matching location-only + filters
fn build_project_count_location<'a>(fq: &'a FinderQuery) -> sqlx::QueryBuilder<sqlx::Sqlite> {
    let mut qb = sqlx::QueryBuilder::new(
        "SELECT COUNT(*) FROM entities e JOIN projects p ON e.target = p.project_id WHERE e.kind = 'Project' AND e.publish = 1 AND (p.point IS NOT NULL OR p.regions IS NOT NULL OR p.entirely_online = 1)",
    );
    apply_project_filters(&mut qb, fq);
    qb
}

/// Push the condition an event must meet to take part in a search by
/// location: it has a place to measure to, can be joined online, or is held
/// anywhere in the world. An event joined online as well as on site counts
/// even without a place, as it does on orrery, and so does one held
/// anywhere, which ranks as an online one does ([`push_event_comparison`]).
fn push_event_is_located(qb: &mut sqlx::QueryBuilder<sqlx::Sqlite>) {
    qb.push(
        "(ev.point IS NOT NULL OR ev.regions IS NOT NULL \
         OR ev.entirely_online = 1 OR ev.also_online = 1 OR ev.location_type = ",
    );
    qb.push_bind(ANYWHERE);
    qb.push(")");
}

/// Count events matching location-only + filters
fn build_event_count_location<'a>(fq: &'a FinderQuery) -> sqlx::QueryBuilder<sqlx::Sqlite> {
    let mut qb = sqlx::QueryBuilder::new(
        "SELECT COUNT(*) FROM entities e JOIN events ev ON e.target = ev.event_id \
         WHERE e.kind = 'Event' AND e.publish = 1 AND ",
    );
    push_event_is_located(&mut qb);
    apply_event_filters(&mut qb, fq);
    qb
}

/// The 14-column row shape produced by the location-ranked project/event
/// subqueries. Shared so the finder's location-only search and the home-page
/// [`nearby_entities`] list decode identically.
type LocationRow = (
    String,         // slug
    String,         // entity_type
    String,         // title
    String,         // description
    String,         // image
    String,         // goal
    String,         // task
    String,         // status
    String,         // limited_to
    String,         // location_display
    Option<String>, // event_begin
    Option<f64>,    // distance_km
    Option<String>, // geo_json
    f64,            // comparison_value
);

/// Map a [`LocationRow`] into a [`FinderResult`].
fn location_row_to_result(row: LocationRow) -> FinderResult {
    FinderResult {
        slug: row.0,
        entity_type: row.1,
        title: row.2,
        description_snippet: make_snippet(&row.3),
        image: row.4,
        goal: row.5,
        task: row.6,
        is_completed: row.7 == "Complete",
        limited_to: row.8,
        location_display: row.9,
        event_begin: row.10,
        distance_km: row.11,
        geo_json: row.12,
    }
}

/// The ranking distance, in kilometres, that stands for "anywhere on Earth".
///
/// Roughly the square root of the Earth's surface area in square kilometres,
/// so a footprint with no measurable size ranks as if it covered the planet,
/// and one with no measurable distance as if it were as far away as that.
const WHOLE_WORLD_KM: f64 = 22583.0;

/// SQL that is true when the `regions` footprint in `table` can be measured on the
/// ellipsoid.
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
///
/// A footprint that fails ranks by the project's point if it has one, and
/// otherwise as covering the whole world.
fn measurable_footprint(table: LocatedTable) -> String {
    let table = table.alias();

    format!(
        "({table}.regions IS NOT NULL \
          AND MbrMinX({table}.regions) >= -180 AND MbrMaxX({table}.regions) <= 180 \
          AND NOT EXISTS ( \
            WITH RECURSIVE part(n) AS ( \
              SELECT 1 UNION ALL SELECT n + 1 FROM part WHERE n < NumGeometries({table}.regions) \
            ) \
            SELECT 1 FROM part \
            WHERE MbrMaxX(GeometryN({table}.regions, n)) - MbrMinX(GeometryN({table}.regions, n)) >= 180 \
          ))"
    )
}

/// Which kind of entity a location-ranked subquery reads, by the alias its
/// table goes under there.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LocatedTable {
    /// `projects p`
    Projects,
    /// `events ev`
    Events,
}

impl LocatedTable {
    fn alias(self) -> &'static str {
        match self {
            LocatedTable::Projects => "p",
            LocatedTable::Events => "ev",
        }
    }
}

/// Push the searcher's location as a SpatiaLite point.
fn push_search_point(qb: &mut sqlx::QueryBuilder<sqlx::Sqlite>, lat: f64, lng: f64) {
    qb.push("MakePoint(");
    qb.push_bind(lng);
    qb.push(", ");
    qb.push_bind(lat);
    qb.push(", 4326)");
}

/// Push the `distance_km` column shown beside a result: from the searcher to
/// the footprint if it is measurable, else to the point, else nothing.
fn push_distance_km(
    qb: &mut sqlx::QueryBuilder<sqlx::Sqlite>,
    table: LocatedTable,
    lat: f64,
    lng: f64,
) {
    let measurable = measurable_footprint(table);
    let table = table.alias();

    qb.push(format!(
        "CASE WHEN {table}.entirely_online = 1 THEN NULL \
              WHEN {measurable} THEN ST_Distance(ST_MakeValid({table}.regions), "
    ));
    push_search_point(qb, lat, lng);
    qb.push(format!(
        ", 1) / 1000.0 WHEN {table}.point IS NOT NULL THEN ST_Distance({table}.point, "
    ));
    push_search_point(qb, lat, lng);
    qb.push(", 1) / 1000.0 ELSE NULL END AS distance_km");
}

/// Push a project's `comparison_value`, the key results sort by: a footprint
/// ranks by its distance plus the square root of its area, so a small area
/// nearby beats a large one that merely reaches this far; a point by plain
/// distance; an online project as if 200 km away.
fn push_project_comparison(qb: &mut sqlx::QueryBuilder<sqlx::Sqlite>, lat: f64, lng: f64) {
    let measurable = measurable_footprint(LocatedTable::Projects);

    qb.push(format!(
        "CASE WHEN p.entirely_online = 1 THEN 200.0 \
              WHEN {measurable} THEN COALESCE(ST_Distance(ST_MakeValid(p.regions), "
    ));
    push_search_point(qb, lat, lng);
    qb.push(format!(
        ", 1) / 1000.0, 0) + COALESCE(NULLIF(SQRT(ST_Area(ST_MakeValid(p.regions), 1) / 1000000.0), 0.0), {WHOLE_WORLD_KM:.1}) \
              WHEN p.point IS NOT NULL THEN COALESCE(ST_Distance(p.point, "
    ));
    push_search_point(qb, lat, lng);
    qb.push(format!(
        ", 1) / 1000.0, {WHOLE_WORLD_KM:.1}) \
              WHEN p.regions IS NOT NULL THEN {WHOLE_WORLD_KM:.1} \
              ELSE 0.0 END * 1.0 AS comparison_value"
    ));
}

/// How far away, in kilometres, an event that can be joined online counts as
/// when ranking by nearness.
const ONLINE_EVENT_KM: f64 = 100.0;

/// Push an event's `comparison_value`: [`push_event_delay`]'s ten kilometres
/// per day until the instance the window selected, plus its distance -- to a
/// footprint, else to its point, with an online event, and one held anywhere
/// in the world whatever place it carries, counted as [`ONLINE_EVENT_KM`]
/// away, and one also joined online counted as no farther. As orrery's
/// `event_distance` does.
///
/// The cap leaves every other event alone because nothing is farther than
/// [`WHOLE_WORLD_KM`]: each arm of the distance is either that or a distance
/// over the Earth's surface, which is at most half its circumference.
fn push_event_comparison(
    qb: &mut sqlx::QueryBuilder<sqlx::Sqlite>,
    lat: f64,
    lng: f64,
    window: &EventWindow,
) {
    let measurable = measurable_footprint(LocatedTable::Events);

    push_event_delay(qb, window);
    qb.push(" + MIN(CASE WHEN ev.entirely_online = 1 OR ev.location_type = ");
    qb.push_bind(ANYWHERE);
    qb.push(format!(
        " THEN {ONLINE_EVENT_KM:.1} \
                WHEN {measurable} THEN COALESCE(ST_Distance(ST_MakeValid(ev.regions), "
    ));
    push_search_point(qb, lat, lng);
    qb.push(
        ", 1) / 1000.0, 0) \
                WHEN ev.point IS NOT NULL THEN COALESCE(ST_Distance(ev.point, ",
    );
    push_search_point(qb, lat, lng);
    qb.push(format!(
        ", 1) / 1000.0, {WHOLE_WORLD_KM:.1}) \
                ELSE {WHOLE_WORLD_KM:.1} END, \
                CASE WHEN ev.also_online = 1 THEN {ONLINE_EVENT_KM:.1} \
                ELSE {WHOLE_WORLD_KM:.1} END) * 1.0 AS comparison_value"
    ));
}

/// Push the location-ranked **project** subquery into `qb` (no filters, no outer
/// wrapper). Shared by [`search_location_only`] and [`nearby_entities`].
/// The distance and `comparison_value` expressions come from
/// [`push_distance_km`] and [`push_project_comparison`], which the text
/// search uses too. Callers append their own filters and close the statement.
fn push_project_location_subquery(qb: &mut sqlx::QueryBuilder<sqlx::Sqlite>, lat: f64, lng: f64) {
    qb.push(
        "SELECT e.slug, 'Project' AS entity_type, p.name AS title, p.description, p.image, \
         p.goal, p.task, p.status, '' AS limited_to, \
         CASE WHEN p.entirely_online = 1 THEN 'Online' \
              WHEN p.city != '' AND p.state != '' THEN p.city || ', ' || p.state \
              WHEN p.location_name != '' THEN p.location_name \
              ELSE '' END AS location_display, \
         NULL AS event_begin, ",
    );
    push_distance_km(qb, LocatedTable::Projects, lat, lng);
    qb.push(
        ", \
         CASE WHEN p.regions IS NOT NULL THEN AsGeoJSON(p.regions) \
              WHEN p.point IS NOT NULL THEN AsGeoJSON(p.point) \
              ELSE NULL END AS geo_json, ",
    );
    push_project_comparison(qb, lat, lng);
    qb.push(
        " \
         FROM entities e JOIN projects p ON e.target = p.project_id \
         WHERE e.kind = 'Project' AND e.publish = 1 \
         AND (p.point IS NOT NULL OR p.regions IS NOT NULL OR p.entirely_online = 1)",
    );
}

/// Push the location-ranked **event** subquery into `qb` (no filters, no outer
/// wrapper). Companion to [`push_project_location_subquery`].
fn push_event_location_subquery(
    qb: &mut sqlx::QueryBuilder<sqlx::Sqlite>,
    lat: f64,
    lng: f64,
    window: &EventWindow,
) {
    qb.push(
        "SELECT e.slug, 'Event' AS entity_type, ev.name AS title, ev.description, ev.image, \
         '' AS goal, '' AS task, '' AS status, ev.limited_to, \
         CASE WHEN ev.entirely_online = 1 THEN 'Online' \
              WHEN ev.city != '' AND ev.state != '' THEN ev.city || ', ' || ev.state \
              WHEN ev.location_name != '' THEN ev.location_name \
              ELSE '' END AS location_display, ",
    );
    push_selected_instance_begin(qb, window, "ei");
    qb.push(" AS event_begin, ");
    push_distance_km(qb, LocatedTable::Events, lat, lng);
    qb.push(
        ", \
         CASE WHEN ev.regions IS NOT NULL THEN AsGeoJSON(ev.regions) \
              WHEN ev.point IS NOT NULL THEN AsGeoJSON(ev.point) \
              ELSE NULL END AS geo_json, ",
    );
    push_event_comparison(qb, lat, lng, window);
    qb.push(
        " \
         FROM entities e JOIN events ev ON e.target = ev.event_id \
         WHERE e.kind = 'Event' AND e.publish = 1 AND ",
    );
    push_event_is_located(qb);
}

/// Push the full location-ranked projects∪events body — both subqueries with
/// their finder filters applied — into `qb`, without the outer wrapper or
/// `ORDER BY`. Shared by [`search_location_only`] and [`nearby_entities`] so the
/// home-page "near you" list and the finder's location search filter and rank
/// identically.
fn push_location_union(
    qb: &mut sqlx::QueryBuilder<sqlx::Sqlite>,
    fq: &FinderQuery,
    lat: f64,
    lng: f64,
    kinds: SearchKinds,
) {
    if kinds.projects() {
        push_project_location_subquery(qb, lat, lng);
        apply_project_filters(qb, fq);
    }
    if kinds.projects() && kinds.events() {
        qb.push(" UNION ALL ");
    }
    if kinds.events() {
        push_event_location_subquery(qb, lat, lng, &EventWindow::from_query(fq));
        apply_event_filters(qb, fq);
    }
}

/// The finder query the home page's "see all" link produces: a bare
/// location-only search (lat/lng set, no other filters). `location_name` is
/// display-only and does not affect results, so it is left unset here.
fn default_location_query(lat: f64, lng: f64) -> FinderQuery {
    FinderQuery {
        q: None,
        lat: Some(lat),
        lng: Some(lng),
        location_name: None,
        page: None,
        location_type: None,
        topic: Vec::new(),
        audience: Vec::new(),
        activity: Vec::new(),
        show_completed: None,
        misc_filter: Vec::new(),
        kind: Vec::new(),
        start: None,
        end: None,
        show_past: None,
    }
}

/// Up to `limit` published projects and events nearest to `(lat, lng)` — the
/// top of the finder's location-only search for the same point. Uses the same
/// default query, filters, and `comparison_value` ranking as
/// [`search_location_only`], so the home-page "near you" list and the finder's
/// "see all" results agree.
pub async fn nearby_entities(lat: f64, lng: f64, limit: i64) -> Result<Vec<FinderResult>, Error> {
    let fq = default_location_query(lat, lng);

    let mut qb: sqlx::QueryBuilder<sqlx::Sqlite> = sqlx::QueryBuilder::new("SELECT * FROM (");
    push_location_union(&mut qb, &fq, lat, lng, SearchKinds::Both);
    qb.push(") ORDER BY comparison_value LIMIT ");
    qb.push_bind(limit.max(0));

    let rows = qb.build_query_as::<LocationRow>().fetch_all(db()).await?;
    Ok(rows.into_iter().map(location_row_to_result).collect())
}

async fn search_location_only(
    fq: &FinderQuery,
    lat: f64,
    lng: f64,
    page: ResultPage,
    kinds: SearchKinds,
) -> Result<FinderSearchResult, Error> {
    // Count
    let proj_count: i64 = if kinds.projects() {
        build_project_count_location(fq)
            .build_query_scalar()
            .fetch_one(db())
            .await?
    } else {
        0
    };
    let evt_count: i64 = if kinds.events() {
        build_event_count_location(fq)
            .build_query_scalar()
            .fetch_one(db())
            .await?
    } else {
        0
    };
    let total = (proj_count + evt_count) as u32;

    let limit = page.limit();
    let offset = page.offset();

    let mut qb: sqlx::QueryBuilder<sqlx::Sqlite> = sqlx::QueryBuilder::new("SELECT * FROM (");

    push_location_union(&mut qb, fq, lat, lng, kinds);

    qb.push(") ORDER BY comparison_value LIMIT ");
    qb.push_bind(limit);
    qb.push(" OFFSET ");
    qb.push_bind(offset);

    let rows = qb.build_query_as::<LocationRow>().fetch_all(db()).await?;

    let results = rows.into_iter().map(location_row_to_result).collect();

    Ok(FinderSearchResult { results, total })
}

/// Run one page of a finder search using the same strategy selection as the
/// `/finder` page: text + location, location only, text only, or browse-all,
/// with the query's facet filters applied in every case.
pub(crate) async fn run_finder_search(
    query: &FinderQuery,
    page: ResultPage,
    style: FtsTermStyle,
    kinds: SearchKinds,
) -> Result<FinderSearchResult, Error> {
    if matches!(kinds, SearchKinds::Neither) {
        return Ok(FinderSearchResult {
            results: Vec::new(),
            total: 0,
        });
    }

    // The filter reads the list from the cache in SQL, so make sure there is
    // one to read.
    if query.has_misc_filter(MiscFilter::ZooniverseAffiliate) {
        zooniverse_affiliates().await?;
    }

    let q = query.q.as_deref().unwrap_or("").trim();
    let has_query = !q.is_empty();

    match (query.lat, query.lng) {
        (Some(lat), Some(lng)) if has_query => {
            search_with_location(query, lat, lng, page, style, kinds).await
        }
        (Some(lat), Some(lng)) => search_location_only(query, lat, lng, page, kinds).await,
        _ if has_query => search_text_only(query, page, style, kinds).await,
        _ => search_all(query, page, kinds).await,
    }
}

#[handler]
pub async fn handle_finder(
    req: &Request,
    _session: &Session,
    Authenticated(user_info): Authenticated,
    device: Device,
    interaction: Interaction,
) -> Result<Response, poem::Error> {
    // A link written for orrery's finder is sent on to the same search in
    // hydra's terms -- before the query is read, since hydra cannot read
    // orrery's. The redirect is temporary so that browsers do not hold on to
    // a translation that may yet improve.
    if let Some(target) = orrery::redirect_target(req.uri().query().unwrap_or("")).await {
        return Ok(Redirect::temporary(target).into_response());
    }

    let QsQuery(query) = QsQuery::<FinderQuery>::from_request_without_body(req).await?;
    let q = query.q.as_deref().unwrap_or("").trim().to_string();
    let lat = query.lat;
    let lng = query.lng;
    let location_name = query.location_name.clone().unwrap_or_default();
    let page = query.page.unwrap_or(1).max(1);

    let has_location = lat.is_some() && lng.is_some();
    let has_query = !q.is_empty();

    let (available_topics, available_audiences, available_activities) =
        load_filter_options().await.map_err(|e| {
            poem::Error::from_string(e.to_string(), poem::http::StatusCode::INTERNAL_SERVER_ERROR)
        })?;

    let kinds = SearchKinds::from_query(&query);

    // What the sidebar is offering, which is what the results answer. The
    // untouched `query` still describes the form, and the links below carry
    // it, so a filter that is out of scope here is waiting where the searcher
    // left it when they narrow the search back to its kind.
    let searched = query.as_offered(kinds, SingleKindFilters::CURRENT);

    let search_result = run_finder_search(
        &searched,
        ResultPage::finder(page),
        FtsTermStyle::Phrase,
        kinds,
    )
    .await
    .unwrap_or_else(|e| {
        tracing::error!("Finder search error: {}", e);
        FinderSearchResult {
            results: Vec::new(),
            total: 0,
        }
    });

    // Log search event
    {
        use common::message::log::SearchEvent;
        use common::service::send;
        use common::timestring::TimeString;

        // The filters that shaped `result_count`, rather than the ones the form
        // carried past them.
        let search_type = match (has_query, has_location) {
            (true, true) => "text_location",
            (false, true) => "location_only",
            (true, false) => "text_only",
            (false, false) => "browse_all",
        };

        let event = SearchEvent {
            when: TimeString::now().to_string(),
            device_id: device.as_ref().to_string(),
            interaction_id: interaction.as_ref().to_string(),
            user_id: user_info.as_ref().map(|u| u.user_id.to_string()),
            query_text: if q.is_empty() { None } else { Some(q.clone()) },
            lat: query.lat,
            lng: query.lng,
            location_name: if query.location_name.as_deref().unwrap_or("").is_empty() {
                None
            } else {
                query.location_name.clone()
            },
            location_type: searched.location_type.clone(),
            topics: if searched.topic.is_empty() {
                None
            } else {
                serde_json::to_string(&searched.topic).ok()
            },
            audiences: if searched.audience.is_empty() {
                None
            } else {
                serde_json::to_string(&searched.audience).ok()
            },
            activities: if searched.activity.is_empty() {
                None
            } else {
                serde_json::to_string(&searched.activity).ok()
            },
            misc_filters: if searched.misc_filter.is_empty() {
                None
            } else {
                serde_json::to_string(&searched.misc_filter).ok()
            },
            show_completed: searched.show_completed.is_some(),
            kinds: Some(kinds.as_params().join(",")),
            show_past: searched.show_past.is_some(),
            event_start: parse_date(&searched.start).map(|date| date.to_string()),
            event_end: parse_date(&searched.end).map(|date| date.to_string()),
            page: page as i32,
            result_count: search_result.total as i32,
            search_type: search_type.to_string(),
        };

        tokio::spawn(async move {
            if let Err(e) = send("log.search_event", event).await {
                tracing::warn!("Failed to log search event: {}", e);
            }
        });
    }

    let total_pages = if search_result.total == 0 {
        0
    } else {
        (search_result.total + FINDER_PER_PAGE - 1) / FINDER_PER_PAGE
    };

    let location_type = query
        .location_type
        .as_deref()
        .unwrap_or("either")
        .to_string();

    let filter_params = query.to_query_string();

    let lat_str = lat.map(|v| v.to_string()).unwrap_or_default();
    let lng_str = lng.map(|v| v.to_string()).unwrap_or_default();

    let layout = StandardLayout::new(
        "/finder",
        FinderContent {
            event_dates: EventCardDates::of(&search_result.results).await?,
            results: search_result.results,
            query: q,
            location_name,
            lat: lat_str,
            lng: lng_str,
            geosearch_key: env!("GEOSEARCH_KEY").to_string(),
            pagination: NumberedPagination::new(page, total_pages, |p| {
                finder_page_href(&filter_params, p)
            }),
            available_topics,
            available_audiences,
            available_activities,
            search_projects: kinds.projects(),
            search_events: kinds.events(),
            single_kind_class: SingleKindFilters::CURRENT.form_class(),
            location_type,
            selected_topics: query.topic.clone(),
            selected_audiences: query.audience.clone(),
            selected_activities: query.activity.clone(),
            show_completed: query.show_completed.is_some(),
            show_past: query.show_past.is_some(),
            event_start: parse_date(&query.start)
                .map(|date| date.to_string())
                .unwrap_or_default(),
            event_end: parse_date(&query.end)
                .map(|date| date.to_string())
                .unwrap_or_default(),
            selected_misc_filters: MiscFilter::ALL
                .into_iter()
                .filter(|filter| query.has_misc_filter(*filter))
                .collect(),
        },
    )
    .prepare(user_info.clone())
    .await
    .map_err(|e| {
        poem::Error::from_string(e.to_string(), poem::http::StatusCode::INTERNAL_SERVER_ERROR)
    })?;

    FinderPage {
        head: Head::default()
            .with_geosearch()
            .with_maplibre()
            .prepare(None)
            .await
            .map_err(|e| {
                poem::Error::from_string(
                    e.to_string(),
                    poem::http::StatusCode::INTERNAL_SERVER_ERROR,
                )
            })?,
        layout,
    }
    .into_response(None)
    .await
    .map_err(|e| {
        poem::Error::from_string(e.to_string(), poem::http::StatusCode::INTERNAL_SERVER_ERROR)
    })
}

#[cfg(test)]
mod tests {
    use assert2::check;

    use super::{
        EVENT_KIND, EventWindow, EventWindowStart, FinderQuery, LocatedTable, MiscFilter,
        PROJECT_KIND, SearchKinds, SingleKindFilters, WHOLE_WORLD_KM, apply_event_filters,
        default_location_query, make_snippet, push_distance_km, push_event_comparison,
        push_event_is_located, push_project_comparison,
    };
    use sqlx::sqlite::{SqliteConnectOptions, SqlitePool, SqlitePoolOptions};

    /// Crosses the antimeridian the way stored regions do: one part either
    /// side of it, each ten degrees wide.
    const SPLIT: &str = "MULTIPOLYGON(((170 -40, 180 -40, 180 -30, 170 -30, 170 -40)), \
                         ((-180 -40, -170 -40, -170 -30, -180 -30, -180 -40)))";

    /// The same box drawn as one ring the long way round.
    const LONG_WAY: &str = "MULTIPOLYGON(((-170 -40, 170 -40, 170 -30, -170 -30, -170 -40)))";

    /// The same box drawn as one ring past 180 degrees.
    const UNWRAPPED: &str = "MULTIPOLYGON(((170 -40, 190 -40, 190 -30, 170 -30, 170 -40)))";

    const WORLD: &str = "MULTIPOLYGON(((-180 -90, 180 -90, 180 90, -180 90, -180 -90)))";

    /// What the finder asks for when nobody has touched the date fields.
    const UPCOMING: EventWindow = EventWindow {
        from: Some(EventWindowStart::Now),
        until: None,
    };

    /// Where the searcher stands: inside the eastern part of [`SPLIT`].
    const LAT: f64 = -35.0;
    const LNG: f64 = -175.0;

    /// A point about 111 km due north of the searcher.
    const POINT_NORTH: &str = "POINT(-175 -34)";

    /// A scratch database with just the columns the ranking reads.
    async fn database() -> SqlitePool {
        // SAFETY: mod_spatialite is a trusted extension, the same one the
        // application loads.
        let options = unsafe { SqliteConnectOptions::new().extension("mod_spatialite") };

        // One connection, because every connection to ":memory:" is a
        // database of its own.
        let pool = SqlitePoolOptions::new()
            .max_connections(1)
            .connect_with(options.filename(":memory:"))
            .await
            .unwrap();

        // Ellipsoidal measurement looks the SRID up in spatial_ref_sys.
        for statement in [
            "SELECT InitSpatialMetadata(1)",
            "CREATE TABLE projects (name TEXT, entirely_online INTEGER, regions BLOB, point BLOB)",
            "CREATE TABLE events (event_id TEXT, name TEXT, entirely_online INTEGER, regions BLOB, point BLOB, \
             also_online INTEGER NOT NULL DEFAULT 0, location_type TEXT NOT NULL DEFAULT '')",
            "CREATE TABLE event_instances (event_id TEXT, begin TEXT, \"end\" TEXT)",
        ] {
            sqlx::query(statement).execute(&pool).await.unwrap();
        }

        pool
    }

    async fn add(
        pool: &SqlitePool,
        table: LocatedTable,
        name: &str,
        regions: Option<&str>,
        point: Option<&str>,
    ) {
        let query = match table {
            LocatedTable::Projects => sqlx::query(
                "INSERT INTO projects VALUES (?, 0, GeomFromText(?, 4326), GeomFromText(?, 4326))",
            )
            .bind(name),
            LocatedTable::Events => sqlx::query(
                "INSERT INTO events (event_id, name, entirely_online, regions, point) \
                 VALUES (?, ?, 0, GeomFromText(?, 4326), GeomFromText(?, 4326))",
            )
            .bind(name)
            .bind(name),
        };

        query.bind(regions).bind(point).execute(pool).await.unwrap();
    }

    /// Each row's name, `distance_km` and `comparison_value`.
    async fn ranked(pool: &SqlitePool, table: LocatedTable) -> Vec<(String, Option<f64>, f64)> {
        let alias = table.alias();

        let mut qb = sqlx::QueryBuilder::new(format!("SELECT {alias}.name, "));
        push_distance_km(&mut qb, table, LAT, LNG);
        qb.push(", ");
        let from = match table {
            LocatedTable::Projects => {
                push_project_comparison(&mut qb, LAT, LNG);
                "projects"
            }
            LocatedTable::Events => {
                push_event_comparison(&mut qb, LAT, LNG, &UPCOMING);
                "events"
            }
        };
        qb.push(format!(" FROM {from} {alias}"));

        qb.build_query_as::<(String, Option<f64>, f64)>()
            .fetch_all(pool)
            .await
            .unwrap()
    }

    fn row<'a>(
        rows: &'a [(String, Option<f64>, f64)],
        name: &str,
    ) -> &'a (String, Option<f64>, f64) {
        rows.iter().find(|r| r.0 == name).unwrap()
    }

    /// A search of the events, with the date fields filled in as given and
    /// everything else left alone.
    fn event_query(start: Option<&str>, end: Option<&str>, show_past: bool) -> FinderQuery {
        FinderQuery {
            start: start.map(str::to_string),
            end: end.map(str::to_string),
            show_past: show_past.then(|| "on".to_string()),
            kind: vec![super::EVENT_KIND.to_string()],
            ..default_location_query(LAT, LNG)
        }
    }

    /// The UTC date `days` from today, as a date field submits it.
    fn utc_date_in(days: i64) -> String {
        let today = jiff::Timestamp::now()
            .to_zoned(jiff::tz::TimeZone::UTC)
            .date();

        today
            .checked_add(jiff::Span::new().days(days))
            .unwrap()
            .to_string()
    }

    /// An event with a single instance, running from `begin` to `end` -- both
    /// SQLite modifiers relative to now -- and stored the way real instances
    /// are, with a `T` and a `Z` around the time of day.
    async fn add_event(pool: &SqlitePool, name: &str, begin: &str, end: &str) {
        sqlx::query(
            "INSERT INTO events (event_id, name, entirely_online, regions, point) \
             VALUES (?, ?, 0, NULL, NULL)",
        )
        .bind(name)
        .bind(name)
        .execute(pool)
        .await
        .unwrap();

        sqlx::query(
            "INSERT INTO event_instances VALUES (?, \
             strftime('%Y-%m-%dT%H:%M:%SZ', 'now', ?), \
             strftime('%Y-%m-%dT%H:%M:%SZ', 'now', ?))",
        )
        .bind(name)
        .bind(begin)
        .bind(end)
        .execute(pool)
        .await
        .unwrap();
    }

    /// When the event `name`'s first date begins.
    async fn first_begin(pool: &SqlitePool, name: &str) -> String {
        sqlx::query_scalar("SELECT MIN(begin) FROM event_instances WHERE event_id = ?")
            .bind(name)
            .fetch_one(pool)
            .await
            .unwrap()
    }

    /// A database holding an event that is over, one under way, and one still
    /// to come.
    async fn three_events() -> SqlitePool {
        let pool = database().await;
        add_event(&pool, "over", "-10 days", "-9 days").await;
        add_event(&pool, "under way", "-1 day", "+1 day").await;
        add_event(&pool, "to come", "+10 days", "+11 days").await;
        pool
    }

    /// The events a query keeps, by name.
    async fn matching(pool: &SqlitePool, query: &FinderQuery) -> Vec<String> {
        let mut qb = sqlx::QueryBuilder::new("SELECT ev.name FROM events ev WHERE 1 = 1");
        apply_event_filters(&mut qb, query);
        qb.push(" ORDER BY ev.name");

        qb.build_query_scalar::<String>()
            .fetch_all(pool)
            .await
            .unwrap()
    }

    #[tokio::test]
    async fn an_event_under_way_has_not_passed() {
        let pool = three_events().await;

        assert_eq!(
            matching(&pool, &event_query(None, None, false)).await,
            vec!["to come".to_string(), "under way".to_string()]
        );
    }

    #[tokio::test]
    async fn an_event_next_begins_with_its_first_date_not_yet_over() {
        let pool = three_events().await;
        // A second date for the event under way, after the one going on.
        sqlx::query(
            "INSERT INTO event_instances VALUES ('under way', \
             strftime('%Y-%m-%dT%H:%M:%SZ', 'now', '+5 days'), \
             strftime('%Y-%m-%dT%H:%M:%SZ', 'now', '+6 days'))",
        )
        .execute(&pool)
        .await
        .unwrap();
        let under_way = first_begin(&pool, "under way").await;
        let to_come = first_begin(&pool, "to come").await;

        let next = crate::event::next_begins(&pool, ["over", "under way", "to come"])
            .await
            .unwrap();

        check!(next.len() == 2);
        check!(next.get("under way").map(|begin| begin.to_string()) == Some(under_way));
        check!(next.get("to come").map(|begin| begin.to_string()) == Some(to_come));
    }

    #[tokio::test]
    async fn an_instance_over_earlier_today_has_passed() {
        let pool = database().await;
        add_event(&pool, "this morning", "-2 seconds", "-1 second").await;

        let next = crate::event::next_begins(&pool, ["this morning"])
            .await
            .unwrap();

        check!(next.is_empty());
    }

    #[tokio::test]
    async fn past_events_come_back_when_they_are_asked_for() {
        let pool = three_events().await;

        assert_eq!(
            matching(&pool, &event_query(None, None, true)).await,
            vec![
                "over".to_string(),
                "to come".to_string(),
                "under way".to_string()
            ]
        );
    }

    #[tokio::test]
    async fn a_date_range_includes_the_whole_of_its_last_day() {
        let pool = three_events().await;

        let last_day = utc_date_in(10);
        assert_eq!(
            matching(&pool, &event_query(None, Some(&last_day), false)).await,
            vec!["to come".to_string(), "under way".to_string()]
        );

        let day_before = utc_date_in(9);
        assert_eq!(
            matching(&pool, &event_query(None, Some(&day_before), false)).await,
            vec!["under way".to_string()]
        );
    }

    #[tokio::test]
    async fn a_start_date_reaches_back_past_the_present() {
        let pool = three_events().await;

        let a_fortnight_ago = utc_date_in(-14);
        assert_eq!(
            matching(&pool, &event_query(Some(&a_fortnight_ago), None, false)).await,
            vec![
                "over".to_string(),
                "to come".to_string(),
                "under way".to_string()
            ]
        );
    }

    #[tokio::test]
    async fn a_date_that_is_not_one_is_no_date_at_all() {
        let pool = three_events().await;

        assert_eq!(
            matching(&pool, &event_query(Some("whenever"), Some(""), false)).await,
            vec!["to come".to_string(), "under way".to_string()]
        );
    }

    #[test]
    fn cleared_toggles_say_so_and_absent_ones_do_not() {
        let kinds = |kind: &[&str]| {
            SearchKinds::from_query(&FinderQuery {
                kind: kind.iter().map(|k| k.to_string()).collect(),
                ..default_location_query(LAT, LNG)
            })
        };

        // A link that predates the toggles, or a bare /finder.
        assert_eq!(kinds(&[]), SearchKinds::Both);
        assert_eq!(kinds(&["none", "project", "event"]), SearchKinds::Both);
        assert_eq!(kinds(&["none", "event"]), SearchKinds::EventsOnly);
        assert_eq!(kinds(&["none", "project"]), SearchKinds::ProjectsOnly);
        assert_eq!(kinds(&["none"]), SearchKinds::Neither);
    }

    /// The toggles ride on `kind[]`, and a browser percent-encodes those
    /// brackets on its way to the finder -- from the `/events` redirect, or
    /// from any link that was written out in full.
    #[tokio::test]
    async fn percent_encoded_kinds_still_parse() {
        use crate::form::QsQuery;
        use poem::FromRequest;

        let request = poem::Request::builder()
            .uri(poem::http::Uri::from_static("/finder?kind%5B%5D=event"))
            .finish();

        let QsQuery(query) = QsQuery::<FinderQuery>::from_request_without_body(&request)
            .await
            .unwrap();

        assert_eq!(SearchKinds::from_query(&query), SearchKinds::EventsOnly);
    }

    /// The finder's reading of `url`, as a click on a link to it delivers it.
    async fn followed(url: &str) -> FinderQuery {
        use crate::form::QsQuery;
        use poem::FromRequest;

        let request = poem::Request::builder()
            .uri(url.parse::<poem::http::Uri>().unwrap())
            .finish();

        let QsQuery(query) = QsQuery::<FinderQuery>::from_request_without_body(&request)
            .await
            .unwrap();

        query
    }

    /// A project page links each of its topics, age groups, activities and
    /// tags to the finder; the finder has to read the link back as the
    /// search it describes, whatever characters the value holds.
    #[tokio::test]
    async fn a_link_to_projects_runs_the_search_it_describes() {
        let url = FinderQuery::projects()
            .with_topic("Ocean, Water, Marine & Terrestrial")
            .with_audience("Teens (13 - 17 years)")
            .with_activity("At the beach")
            .with_text("sea #stars")
            .url();

        let query = followed(&url).await;

        assert_eq!(SearchKinds::from_query(&query), SearchKinds::ProjectsOnly);
        assert_eq!(query.topic, ["Ocean, Water, Marine & Terrestrial"]);
        assert_eq!(query.audience, ["Teens (13 - 17 years)"]);
        assert_eq!(query.activity, ["At the beach"]);
        assert_eq!(query.q.as_deref(), Some("sea #stars"));
    }

    /// Activities and the miscellaneous filters narrow projects alone, so a
    /// link naming one must not leave the search open to events, where the
    /// finder would set it aside.
    #[tokio::test]
    async fn a_link_to_a_project_only_filter_keeps_it_in_force() {
        for filter in MiscFilter::ALL {
            let query = followed(&FinderQuery::projects().with_misc_filter(filter).url()).await;
            let kinds = SearchKinds::from_query(&query);

            assert!(
                query
                    .as_offered(kinds, SingleKindFilters::CURRENT)
                    .has_misc_filter(filter),
                "{filter:?}"
            );
        }
    }

    #[test]
    fn a_query_naming_no_filter_has_none_in_force() {
        let query = FinderQuery {
            misc_filter: vec!["no_such_filter".to_string()],
            ..FinderQuery::default()
        };

        assert!(
            MiscFilter::ALL
                .into_iter()
                .all(|filter| !query.has_misc_filter(filter))
        );
    }

    #[test]
    fn a_bare_search_links_to_the_bare_finder() {
        assert_eq!(FinderQuery::default().url(), "/finder");
    }

    /// The two lists of what narrows projects alone must agree, or a link
    /// built to keep such a filter in force would lose it.
    #[test]
    fn what_is_set_aside_is_what_narrows_projects_alone() {
        let mut query = every_filter();
        assert!(query.narrows_projects_only());

        query.set_aside_project_filters();
        assert!(!query.narrows_projects_only(), "{query:?}");

        for narrowed in [
            FinderQuery::projects().with_activity("At night"),
            FinderQuery::projects().with_misc_filter(MiscFilter::HasApp),
            FinderQuery {
                show_completed: Some("on".to_string()),
                ..FinderQuery::default()
            },
        ] {
            assert!(narrowed.narrows_projects_only(), "{narrowed:?}");
        }

        assert!(
            !FinderQuery::default()
                .with_topic("Birds")
                .with_audience("Adults")
                .with_text("owls")
                .narrows_projects_only()
        );
    }

    /// Everything a sidebar can be filled in with, so that what survives
    /// [`FinderQuery::as_offered`] is the whole of what a search is offered.
    fn every_filter() -> FinderQuery {
        FinderQuery {
            topic: vec!["Birds".to_string()],
            audience: vec!["Kids".to_string()],
            activity: vec!["At home".to_string()],
            misc_filter: vec!["has_app".to_string()],
            show_completed: Some("on".to_string()),
            start: Some("2026-10-01".to_string()),
            end: Some("2026-10-31".to_string()),
            show_past: Some("on".to_string()),
            ..default_location_query(LAT, LNG)
        }
    }

    #[test]
    fn a_search_of_both_kinds_is_offered_only_what_they_share() {
        let both = every_filter().as_offered(SearchKinds::Both, SingleKindFilters::HeldBack);

        // Shared ground: every kind of result can be judged by these.
        assert_eq!(both.topic, vec!["Birds".to_string()]);
        assert_eq!(both.audience, vec!["Kids".to_string()]);
        assert_eq!(both.lat, Some(LAT));

        // A project's filters would leave the events unvetted, and the dates
        // would leave the projects unvetted, so neither set is in play.
        assert!(both.activity.is_empty());
        assert!(both.misc_filter.is_empty());
        assert!(both.show_completed.is_none());
        assert!(both.start.is_none());
        assert!(both.end.is_none());
        assert!(both.show_past.is_none());
    }

    #[test]
    fn a_search_of_one_kind_is_offered_that_kinds_filters() {
        let projects =
            every_filter().as_offered(SearchKinds::ProjectsOnly, SingleKindFilters::HeldBack);

        assert_eq!(projects.audience, vec!["Kids".to_string()]);
        assert_eq!(projects.activity, vec!["At home".to_string()]);
        assert_eq!(projects.misc_filter, vec!["has_app".to_string()]);
        assert!(projects.show_completed.is_some());
        assert!(projects.start.is_none());
        assert!(projects.show_past.is_none());

        let events =
            every_filter().as_offered(SearchKinds::EventsOnly, SingleKindFilters::HeldBack);

        assert_eq!(events.start.as_deref(), Some("2026-10-01"));
        assert_eq!(events.end.as_deref(), Some("2026-10-31"));
        assert!(events.show_past.is_some());
        assert_eq!(events.audience, vec!["Kids".to_string()]);
        assert!(events.activity.is_empty());
        assert!(events.show_completed.is_none());
    }

    /// Marking the filters instead keeps them in force wherever the sidebar
    /// still shows them, which is the whole point of the other policy: what is
    /// on display is what narrowed the results, either way round.
    #[test]
    fn marked_filters_are_in_force_in_a_search_of_both_kinds() {
        let both = every_filter().as_offered(SearchKinds::Both, SingleKindFilters::Marked);

        assert_eq!(both.activity, vec!["At home".to_string()]);
        assert_eq!(both.start.as_deref(), Some("2026-10-01"));
        assert!(both.show_completed.is_some());
        assert!(both.show_past.is_some());

        // A kind the search does not cover still has nothing to say about it.
        let events = every_filter().as_offered(SearchKinds::EventsOnly, SingleKindFilters::Marked);

        assert!(events.activity.is_empty());
        assert_eq!(events.end.as_deref(), Some("2026-10-31"));
    }

    /// Only one policy can be on the page at a time, and the stylesheet knows
    /// which by the class the form carries.
    #[test]
    fn each_policy_marks_the_form_its_own_way() {
        assert!(SingleKindFilters::HeldBack.form_class().is_empty());
        assert!(!SingleKindFilters::Marked.form_class().is_empty());
    }

    /// What is out of scope stays in the link, or narrowing the search back to
    /// its kind would find the field empty.
    #[test]
    fn a_link_still_carries_a_filter_the_search_set_aside() {
        let query = FinderQuery {
            kind: vec![PROJECT_KIND.to_string(), EVENT_KIND.to_string()],
            ..every_filter()
        };

        assert!(
            query
                .as_offered(SearchKinds::Both, SingleKindFilters::HeldBack)
                .activity
                .is_empty()
        );
        assert!(query.to_query_string().contains("activity[]=At%20home"));
    }

    #[test]
    fn a_link_carries_the_filters_that_narrow_the_search() {
        let query = FinderQuery {
            kind: vec!["none".to_string(), "event".to_string()],
            start: Some("2026-10-01".to_string()),
            end: Some("whenever".to_string()),
            show_past: Some("on".to_string()),
            ..default_location_query(LAT, LNG)
        };

        let params = query.to_query_string();

        assert!(params.contains("kind[]=event"), "{params}");
        assert!(!params.contains("kind[]=project"), "{params}");
        assert!(params.contains("start=2026-10-01"), "{params}");
        assert!(params.contains("show_past=on"), "{params}");
        // A date field that holds no date says nothing.
        assert!(!params.contains("end="), "{params}");

        // Both kinds is what a link with no kinds at all already means.
        let both = FinderQuery {
            kind: vec![
                "none".to_string(),
                "project".to_string(),
                "event".to_string(),
            ],
            ..default_location_query(LAT, LNG)
        };
        assert!(!both.to_query_string().contains("kind[]"));
    }

    #[tokio::test]
    async fn a_region_split_at_the_antimeridian_is_measured() {
        let pool = database().await;
        add(&pool, LocatedTable::Projects, "split", Some(SPLIT), None).await;

        let rows = ranked(&pool, LocatedTable::Projects).await;
        let (_, distance, comparison) = row(&rows, "split");

        // The searcher stands inside it, and its two 10x10 degree parts at
        // these latitudes come to about two million square kilometres.
        assert_eq!(*distance, Some(0.0));
        assert!((1_400.0..1_430.0).contains(comparison), "{comparison}");
    }

    #[tokio::test]
    async fn an_unmeasurable_footprint_ranks_by_its_point() {
        let pool = database().await;

        for (name, regions) in [("long way", LONG_WAY), ("unwrapped", UNWRAPPED)] {
            add(
                &pool,
                LocatedTable::Projects,
                name,
                Some(regions),
                Some(POINT_NORTH),
            )
            .await;
        }

        let rows = ranked(&pool, LocatedTable::Projects).await;

        for name in ["long way", "unwrapped"] {
            let (_, distance, comparison) = row(&rows, name);
            let distance = distance.unwrap();

            assert!((110.0..112.0).contains(&distance), "{name}: {distance}");
            assert_eq!(*comparison, distance, "{name}");
        }
    }

    #[tokio::test]
    async fn an_unmeasurable_footprint_without_a_point_covers_the_world() {
        let pool = database().await;
        add(&pool, LocatedTable::Projects, "world", Some(WORLD), None).await;
        add(
            &pool,
            LocatedTable::Projects,
            "long way",
            Some(LONG_WAY),
            None,
        )
        .await;
        add(
            &pool,
            LocatedTable::Events,
            "long way",
            Some(LONG_WAY),
            None,
        )
        .await;

        for table in [LocatedTable::Projects, LocatedTable::Events] {
            for (name, distance, comparison) in ranked(&pool, table).await {
                assert_eq!(distance, None, "{table:?} {name}");
                assert_eq!(comparison, WHOLE_WORLD_KM, "{table:?} {name}");
            }
        }
    }

    /// Make the event named `name` one also joined online.
    async fn also_online(pool: &SqlitePool, name: &str) {
        sqlx::query("UPDATE events SET also_online = 1 WHERE name = ?")
            .bind(name)
            .execute(pool)
            .await
            .unwrap();
    }

    /// Mark the event `name` as held anywhere in the world.
    async fn anywhere(pool: &SqlitePool, name: &str) {
        sqlx::query("UPDATE events SET location_type = ? WHERE name = ?")
            .bind(super::ANYWHERE)
            .bind(name)
            .execute(pool)
            .await
            .unwrap();
    }

    /// The events that take part in a search by location, by name.
    async fn located(pool: &SqlitePool) -> Vec<String> {
        let mut qb = sqlx::QueryBuilder::new("SELECT ev.name FROM events ev WHERE ");
        push_event_is_located(&mut qb);
        qb.push(" ORDER BY ev.name");

        qb.build_query_scalar().fetch_all(pool).await.unwrap()
    }

    #[tokio::test]
    async fn an_event_held_anywhere_ranks_as_an_online_one_wherever_its_place() {
        let pool = database().await;
        add(&pool, LocatedTable::Events, "anywhere", None, None).await;
        add(
            &pool,
            LocatedTable::Events,
            "anywhere with a point",
            None,
            Some(POINT_NORTH),
        )
        .await;
        add(&pool, LocatedTable::Events, "nowhere", None, None).await;
        anywhere(&pool, "anywhere").await;
        anywhere(&pool, "anywhere with a point").await;

        check!(located(&pool).await == ["anywhere", "anywhere with a point"]);

        let rows = ranked(&pool, LocatedTable::Events).await;
        for name in ["anywhere", "anywhere with a point"] {
            let (_, _, comparison) = row(&rows, name);
            check!(*comparison == super::ONLINE_EVENT_KM, "{name}");
        }
    }

    #[tokio::test]
    async fn an_event_also_online_is_no_farther_than_an_online_one() {
        let pool = database().await;

        // About 55 km north of the searcher, and half a world away.
        let near = "POINT(-175 -34.5)";
        let far = "POINT(5 35)";
        for name in ["near hybrid", "near"] {
            add(&pool, LocatedTable::Events, name, None, Some(near)).await;
        }
        for name in ["far hybrid", "far"] {
            add(&pool, LocatedTable::Events, name, None, Some(far)).await;
        }
        also_online(&pool, "near hybrid").await;
        also_online(&pool, "far hybrid").await;

        let rows = ranked(&pool, LocatedTable::Events).await;

        // Where it is stays where it is; only its rank is capped.
        let (_, near_distance, near_comparison) = row(&rows, "near hybrid");
        check!((54.0..57.0).contains(&near_distance.unwrap()));
        check!(*near_comparison == near_distance.unwrap());

        let (_, far_distance, far_comparison) = row(&rows, "far hybrid");
        check!(far_distance.unwrap() > 10_000.0);
        check!(*far_comparison == super::ONLINE_EVENT_KM);

        check!(row(&rows, "near").2 == near_distance.unwrap());
        check!(row(&rows, "far").2 == far_distance.unwrap());
    }

    #[tokio::test]
    async fn a_hybrid_event_is_both_online_and_on_site() {
        let pool = database().await;
        add(
            &pool,
            LocatedTable::Events,
            "hybrid",
            None,
            Some(POINT_NORTH),
        )
        .await;
        add(
            &pool,
            LocatedTable::Events,
            "on site",
            None,
            Some(POINT_NORTH),
        )
        .await;
        add(&pool, LocatedTable::Events, "online", None, None).await;
        also_online(&pool, "hybrid").await;
        sqlx::query("UPDATE events SET entirely_online = 1 WHERE name = 'online'")
            .execute(&pool)
            .await
            .unwrap();

        let filtered = |location_type: &str| FinderQuery {
            location_type: Some(location_type.to_string()),
            ..event_query(None, None, true)
        };

        check!(matching(&pool, &filtered("remote")).await == ["hybrid", "online"]);
        check!(matching(&pool, &filtered("onsite")).await == ["hybrid", "on site"]);
    }

    #[tokio::test]
    async fn a_hybrid_event_without_a_place_is_found_as_an_online_one() {
        let pool = database().await;
        add(&pool, LocatedTable::Events, "hybrid", None, None).await;
        add(&pool, LocatedTable::Events, "nowhere", None, None).await;
        also_online(&pool, "hybrid").await;

        check!(located(&pool).await == ["hybrid"]);

        let rows = ranked(&pool, LocatedTable::Events).await;
        let (_, distance, comparison) = row(&rows, "hybrid");
        check!(*distance == None);
        check!(*comparison == super::ONLINE_EVENT_KM);
    }

    #[test]
    fn delta_description_renders_as_plain_text() {
        let delta = r#"{"ops":[{"insert":"Fight malaria from home by analyzing images.\n"}]}"#;
        let snippet = make_snippet(delta);
        assert_eq!(snippet, "Fight malaria from home by analyzing images.");
        assert!(!snippet.contains('{'));
    }

    #[test]
    fn html_description_is_stripped_to_text() {
        let snippet = make_snippet("<p>Hello <strong>world</strong></p>");
        assert!(snippet.contains("Hello"));
        assert!(snippet.contains("world"));
        assert!(!snippet.contains('<'));
    }

    #[test]
    fn plain_text_passes_through() {
        assert_eq!(make_snippet("Just plain text"), "Just plain text");
    }

    /// One project per case the finder's listing rule decides, named for it.
    async fn finder_projects() -> SqlitePool {
        // SAFETY: mod_spatialite is a trusted extension, the same one the
        // application loads.
        let options = unsafe { SqliteConnectOptions::new().extension("mod_spatialite") };
        let pool = SqlitePoolOptions::new()
            .max_connections(1)
            .connect_with(options.filename(":memory:"))
            .await
            .unwrap();

        sqlx::query(
            "CREATE TABLE projects (project_id TEXT, name TEXT, flagged INTEGER, \
             duplicate INTEGER, is_test INTEGER, draft INTEGER, status TEXT, \"end\" TEXT, \
             point BLOB)",
        )
        .execute(&pool)
        .await
        .unwrap();

        for (name, status, end, flagged, duplicate, is_test, draft) in [
            ("pending", "Pending", "", 0, 0, 0, 0),
            ("active", "Active", "", 0, 0, 0, 0),
            ("periodic", "Periodically Active", "", 0, 0, 0, 0),
            ("hiatus", "Hiatus", "", 0, 0, 0, 0),
            ("complete", "Complete", "", 0, 0, 0, 0),
            ("expired", "Expired", "2000-01-01", 0, 0, 0, 0),
            ("hidden", "Hidden", "", 0, 0, 0, 0),
            ("ended", "Active", "2000-01-01", 0, 0, 0, 0),
            ("flagged", "Active", "", 1, 0, 0, 0),
            ("duplicate", "Active", "", 0, 1, 0, 0),
            ("test", "Active", "", 0, 0, 1, 0),
            ("stale-draft", "Active", "", 0, 0, 0, 1),
        ] {
            sqlx::query("INSERT INTO projects VALUES (?, ?, ?, ?, ?, ?, ?, ?, NULL)")
                .bind(name)
                .bind(name)
                .bind(flagged)
                .bind(duplicate)
                .bind(is_test)
                .bind(draft)
                .bind(status)
                .bind(end)
                .execute(&pool)
                .await
                .unwrap();
        }

        pool
    }

    /// The projects a finder search lists, by name.
    async fn finder_lists(pool: &SqlitePool, show_completed: bool) -> Vec<String> {
        let query = FinderQuery {
            show_completed: show_completed.then(|| "on".to_string()),
            ..default_location_query(LAT, LNG)
        };

        let mut qb = sqlx::QueryBuilder::new("SELECT p.name FROM projects p WHERE 1 = 1");
        super::apply_project_filters(&mut qb, &query);
        qb.push(" ORDER BY p.name");

        qb.build_query_scalar::<String>()
            .fetch_all(pool)
            .await
            .unwrap()
    }

    #[tokio::test]
    async fn the_finder_lists_what_can_still_be_joined() {
        let pool = finder_projects().await;

        assert_eq!(
            finder_lists(&pool, false).await,
            ["active", "hiatus", "pending", "periodic", "stale-draft"]
        );
    }

    #[tokio::test]
    async fn finished_projects_come_back_when_asked_for_but_hidden_ones_never_do() {
        let pool = finder_projects().await;

        assert_eq!(
            finder_lists(&pool, true).await,
            [
                "active",
                "complete",
                "ended",
                "expired",
                "hiatus",
                "pending",
                "periodic",
                "stale-draft"
            ]
        );
    }

    /// A scratch database with the columns `entities_fts_documents` reads and
    /// the index, view and triggers as the migration that defines them leaves
    /// them.
    async fn fts_database() -> SqlitePool {
        let pool = SqlitePoolOptions::new()
            .max_connections(1)
            .connect_with(SqliteConnectOptions::new().filename(":memory:"))
            .await
            .unwrap();

        sqlx::raw_sql(
            "CREATE TABLE entities (slug TEXT, kind TEXT, target TEXT, publish BOOLEAN NOT NULL DEFAULT 1);
             CREATE TABLE projects (project_id TEXT, name TEXT, presenter TEXT DEFAULT '',
                 description TEXT DEFAULT '', goal TEXT DEFAULT '', task TEXT DEFAULT '',
                 search_terms TEXT DEFAULT '', tags_text TEXT DEFAULT '', url TEXT DEFAULT '');
             CREATE TABLE events (event_id TEXT, name TEXT, presenter TEXT DEFAULT '',
                 entirely_online INTEGER DEFAULT 0, location_name TEXT DEFAULT '',
                 description TEXT DEFAULT '', tags_text TEXT DEFAULT '');
             CREATE TABLE pagecontent (pagecontent_id TEXT, content BLOB, name TEXT, kind TEXT);
             CREATE VIRTUAL TABLE entities_fts USING fts5(
                 slug UNINDEXED, entity_type UNINDEXED, entity_id UNINDEXED, title, summary);",
        )
        .execute(&pool)
        .await
        .unwrap();

        sqlx::raw_sql(include_str!(
            "../migrations/20261029192813_entities_fts_documents.sql"
        ))
        .execute(&pool)
        .await
        .unwrap();

        pool
    }

    async fn add_project(pool: &SqlitePool, id: &str, name: &str, description: &str, url: &str) {
        sqlx::query("INSERT INTO entities (slug, kind, target) VALUES (?, 'Project', ?)")
            .bind(id)
            .bind(id)
            .execute(pool)
            .await
            .unwrap();
        sqlx::query(
            "INSERT INTO projects (project_id, name, description, url) VALUES (?, ?, ?, ?)",
        )
        .bind(id)
        .bind(name)
        .bind(description)
        .bind(url)
        .execute(pool)
        .await
        .unwrap();
    }

    /// The slugs `entities_fts` matches for `term`, a bare FTS5 query.
    async fn fts_matches(pool: &SqlitePool, term: &str) -> Vec<String> {
        sqlx::query_scalar("SELECT slug FROM entities_fts WHERE entities_fts MATCH ? ORDER BY slug")
            .bind(term)
            .fetch_all(pool)
            .await
            .unwrap()
    }

    #[tokio::test]
    async fn the_index_holds_description_text_and_url_hosts_and_follows_edits() {
        let pool = fts_database().await;
        add_project(
            &pool,
            "beluga",
            "Beluga Bits",
            r#"{"ops":[{"insert":"Classify "},{"insert":"whales","attributes":{"bold":true}},{"insert":{"image":"x.png"}},{"insert":"\n"}]}"#,
            "https://www.zooniverse.org/projects/stephenresearch/beluga-bits?tab=about",
        )
        .await;

        // The Delta's text is searchable; its JSON is not.
        assert_eq!(fts_matches(&pool, "whales").await, ["beluga"]);
        assert!(fts_matches(&pool, "attributes").await.is_empty());

        // The URL's host is searchable; its path and query are not.
        assert_eq!(fts_matches(&pool, "zooniverse").await, ["beluga"]);
        assert!(fts_matches(&pool, "projects").await.is_empty());
        assert!(fts_matches(&pool, "tab").await.is_empty());

        sqlx::query("UPDATE projects SET goal = 'narwhals' WHERE project_id = 'beluga'")
            .execute(&pool)
            .await
            .unwrap();
        assert_eq!(fts_matches(&pool, "narwhals").await, ["beluga"]);

        sqlx::query("UPDATE entities SET publish = 0 WHERE slug = 'beluga'")
            .execute(&pool)
            .await
            .unwrap();
        assert!(fts_matches(&pool, "narwhals").await.is_empty());
    }

    #[tokio::test]
    async fn name_matches_rank_ahead_of_matches_elsewhere() {
        let pool = fts_database().await;
        add_project(
            &pool,
            "hosted",
            "Kelp Quest",
            "",
            "https://www.zooniverse.org/projects/x/kelp",
        )
        .await;
        add_project(
            &pool,
            "named",
            "Zooniverse Classroom",
            "",
            "https://example.org/",
        )
        .await;
        add_project(
            &pool,
            "mentioned",
            "Penguin Watch",
            "Classify penguins on Zooniverse. Zooniverse hosts it.",
            "",
        )
        .await;

        let ranked = sqlx::QueryBuilder::new(format!(
            "SELECT slug, {title_match} FROM entities_fts WHERE entities_fts MATCH 'zooniverse' \
             ORDER BY {title_match} DESC, {relevance}",
            title_match = super::FTS_TITLE_MATCH,
            relevance = super::FTS_RELEVANCE,
        ))
        .build_query_as::<(String, bool)>()
        .fetch_all(&pool)
        .await
        .unwrap();

        assert_eq!(ranked[0], ("named".to_string(), true));
        assert!(ranked[1..].iter().all(|(_, title_match)| !title_match));
        assert_eq!(ranked.len(), 3);
    }
}
