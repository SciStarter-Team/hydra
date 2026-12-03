//! The Event Finder, at `/events`, as orrery's (`src/finder/events.rs`
//! there): the upcoming events, searched by where they're held (near the
//! visitor, near a place, or in all locations), whether ones online or that
//! can be done anywhere are wanted too, when, and what type, with the results
//! as cards or on a map.
//!
//! It opens with what's near the visitor, as far as their network address
//! tells, and offers what's online or can be done anywhere from there. A
//! search near somewhere that finds nothing shows what's in all locations
//! instead, and says so.
//!
//! The types an address asks for are given by list (`format`, `venue`,
//! `program`, by slug), since a slug names a value only within its list;
//! orrery's `type`, an orrery id or a name, is read too, so that its links
//! ask for the same here. The topics and ages an address asks for, which the
//! links on events' pages do and the form doesn't, are given as the Project
//! Finder's are.

use std::net::IpAddr;

use anyhow::Error;
use common::{request_kind::RequestKind, shared::db, timestring::TimeString};
use jiff::{Timestamp, ToSpan, civil::Date, tz::TimeZone};
use poem::{Request, Response, handler, http::StatusCode, web::RealIp};
use sailfish::TemplateOnce;
use serde::Serialize;
use sqlx::{QueryBuilder, Row, Sqlite, SqlitePool};

use super::{
    card::{Card, FinderCard, cards},
    link::choice_param,
    location::{self, Location},
    pager::Pager,
    params::FinderParams,
    query::{
        Hit, HitKind, Located, OnlineEvents, coordinate, done_anywhere, held_somewhere,
        push_in_state, push_online_event_condition, push_search_point, push_tag_condition,
    },
    view::{Chip, SearchLog, address},
    when::{Month, When},
};
use crate::{
    choice::{ChoiceList, ChoiceLists, ChoiceValue, ValueKey, push_picks_any},
    component::{
        Head,
        detail_page::{PageHead, page_response},
    },
    event::type_is_chosen,
    geocode::us_states::{self, UsState},
    middleware::{
        analytics::{Device, Interaction},
        authorization::Authenticated,
    },
    search::query::FinderQuery,
};

/// Where the finder is.
pub const PATH: &str = "/events";

/// How many events make a page: twelve fill every row of the grid, in
/// one, two or three columns.
pub const PAGE_SIZE: u32 = 12;

/// How near a place an event has to be to count as near it: 50 miles, as
/// orrery's has it.
const NEAR_METRES: f64 = 80_467.2;

/// The zone a date is read in when the visitor's browser didn't say theirs.
const DEFAULT_ZONE: &str = "UTC";

/// The lists of event types, in the order the form offers them.
const TYPE_LISTS: [ChoiceList; 3] = [
    ChoiceList::EventFormat,
    ChoiceList::EventVenue,
    ChoiceList::EventProgram,
];

/// Where the visitor wants events held.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Whereabouts {
    /// Near the visitor, by their network address, which never asks them.
    #[default]
    NearMe,

    /// At a place they name.
    AtPlace,

    AllLocations,

    /// Online, and nothing else.
    Online,
}

impl Whereabouts {
    pub const ALL: [Whereabouts; 4] = [
        Whereabouts::NearMe,
        Whereabouts::AtPlace,
        Whereabouts::AllLocations,
        Whereabouts::Online,
    ];

    fn from_param(param: &str) -> Option<Whereabouts> {
        Whereabouts::ALL
            .into_iter()
            .find(|whereabouts| whereabouts.param() == param)
    }

    pub fn param(self) -> &'static str {
        match self {
            Whereabouts::AllLocations => "any",
            Whereabouts::Online => "online",
            Whereabouts::NearMe => "near",
            Whereabouts::AtPlace => "place",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Whereabouts::AllLocations => "All locations",
            Whereabouts::Online => "Virtual only",
            Whereabouts::NearMe => "Near me",
            Whereabouts::AtPlace => "Other location…",
        }
    }

    /// Whether it's near somewhere in particular.
    pub fn is_near_somewhere(self) -> bool {
        match self {
            Whereabouts::NearMe | Whereabouts::AtPlace => true,
            Whereabouts::AllLocations | Whereabouts::Online => false,
        }
    }
}

/// Which way the results are shown.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Display {
    #[default]
    Cards,
    Map,
}

/// An event type asked for: a value of one of the event lists.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EventType {
    pub list: ChoiceList,
    pub slug: String,
}

/// A search of the upcoming events.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct EventSearch {
    pub whereabouts: Whereabouts,

    /// The place searched near or at.
    pub location: Location,

    /// Whether online events are wanted as well as the ones held there.
    pub with_online: bool,

    /// Whether events that can be done anywhere are wanted as well as the
    /// ones near somewhere.
    pub with_anywhere: bool,

    pub when: When,

    /// The time zone the days are days in.
    pub zone: String,

    pub types: Vec<EventType>,

    /// The slugs of the topics and ages asked for.
    pub topics: Vec<String>,
    pub ages: Vec<String>,
    pub tag: String,
    pub display: Display,
}

/// The time a search covers: up to `until`, or on without end.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Span {
    pub from: Timestamp,
    pub until: Option<Timestamp>,
}

/// Where a search is narrowed to.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Area {
    Near { longitude: f64, latitude: f64 },
    State(&'static UsState),
}

/// An event on the map.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct MapEvent {
    pub name: String,
    link: String,
    longitude: f64,
    latitude: f64,
}

impl EventSearch {
    /// The search an address asks for, the place in it not yet looked up.
    /// `online`, present with any value or none, asks for online events:
    /// beside `where`, as well as the events there; without it, for nothing
    /// else, as orrery's Vue finder's addresses asked, which links still
    /// use, as they do `place`. `anywhere`, the same way, asks for events
    /// that can be done anywhere beside the ones near somewhere.
    pub fn of(params: &FinderParams, lists: &ChoiceLists) -> EventSearch {
        let given = params.last("where").unwrap_or_default();
        let mut whereabouts = Whereabouts::from_param(given).unwrap_or_default();
        let mut location = params.last("location").unwrap_or_default().to_owned();
        let online = params.all("online").next().is_some();
        if given.is_empty() {
            if online {
                whereabouts = Whereabouts::Online;
            }
            if let Some(place) = params.last("place").filter(|place| !place.is_empty()) {
                whereabouts = Whereabouts::AtPlace;
                location = place.to_owned();
            }
        }

        let mut types: Vec<EventType> = Vec::new();
        let mut add = |kind: EventType| {
            if !types.contains(&kind) {
                types.push(kind);
            }
        };
        for list in TYPE_LISTS {
            for slug in params.choices(list, lists) {
                add(EventType { list, slug });
            }
        }
        for given in params
            .all("type")
            .map(str::trim)
            .filter(|given| !given.is_empty())
        {
            let named = TYPE_LISTS.into_iter().find_map(|list| {
                ChoiceValue::addressed(lists.get(list), given).map(|value| EventType {
                    list,
                    slug: value.slug.clone(),
                })
            });
            if let Some(kind) = named {
                add(kind);
            }
        }

        let zone = params.last("tz").unwrap_or_default();
        let zone = if !zone.is_empty() && TimeZone::get(zone).is_ok() {
            zone.to_owned()
        } else {
            DEFAULT_ZONE.to_owned()
        };

        EventSearch {
            whereabouts,
            with_online: online && whereabouts != Whereabouts::Online,
            with_anywhere: params.all("anywhere").next().is_some()
                && whereabouts.is_near_somewhere(),
            location: Location {
                name: location,
                point: coordinate(params.last("longitude"))
                    .zip(coordinate(params.last("latitude")))
                    .map(|(longitude, latitude)| common::message::location::Point {
                        latitude,
                        longitude,
                    }),
            },
            when: When::from_params(
                params.last("when").unwrap_or_default(),
                params.last("month").unwrap_or_default(),
            ),
            zone,
            types,
            topics: params.choices(ChoiceList::Topic, lists),
            ages: params.choices(ChoiceList::Audience, lists),
            tag: params.last("tag").unwrap_or_default().to_owned(),
            display: if params.all("map").next().is_some() {
                Display::Map
            } else {
                Display::Cards
            },
        }
    }

    /// The search as the finder's address spells it, which reads back as
    /// the same search: what differs from the search the page opens with.
    pub fn params(&self) -> Vec<(&'static str, String)> {
        let mut params = Vec::new();
        if self.whereabouts != Whereabouts::default() || self.with_online || self.with_anywhere {
            params.push(("where", self.whereabouts.param().to_owned()));
        }
        if self.whereabouts == Whereabouts::AtPlace {
            if !self.location.name.is_empty() {
                params.push(("location", self.location.name.clone()));
            }
            if let Some(point) = self.location.point {
                params.push(("longitude", point.longitude.to_string()));
                params.push(("latitude", point.latitude.to_string()));
            }
        }
        if self.with_online {
            params.push(("online", "1".to_owned()));
        }
        if self.with_anywhere {
            params.push(("anywhere", "1".to_owned()));
        }
        if self.when != When::Any {
            params.push(("when", self.when.param().to_owned()));
            if let Some(month) = self.when.month() {
                params.push(("month", month.param()));
            }
            if self.zone != DEFAULT_ZONE {
                params.push(("tz", self.zone.clone()));
            }
        }
        for list in TYPE_LISTS {
            params.extend(
                self.types
                    .iter()
                    .filter(|kind| kind.list == list)
                    .map(|kind| (choice_param(list), kind.slug.clone())),
            );
        }
        for (list, chosen) in self.picks() {
            params.extend(chosen.iter().map(|slug| (choice_param(list), slug.clone())));
        }
        if !self.tag.is_empty() {
            params.push(("tag", self.tag.clone()));
        }
        if self.display == Display::Map {
            params.push(("map", String::new()));
        }
        params
    }

    /// The lists besides the types an address may ask for values of, and
    /// the slugs of those it did.
    fn picks(&self) -> [(ChoiceList, &Vec<String>); 2] {
        [
            (ChoiceList::Topic, &self.topics),
            (ChoiceList::Audience, &self.ages),
        ]
    }

    /// The search without the pick `slug` of the list `list`.
    fn without_pick(&self, list: ChoiceList, slug: &str) -> EventSearch {
        let mut without = self.clone();
        for (of, picks) in [
            (ChoiceList::Topic, &mut without.topics),
            (ChoiceList::Audience, &mut without.ages),
        ] {
            if of == list {
                picks.retain(|pick| pick != slug);
            }
        }
        without
    }

    /// Where the search is, its results shown as `display` shows them.
    pub fn shown_address(&self, display: Display) -> String {
        search_address(
            &EventSearch {
                display,
                ..self.clone()
            },
            1,
        )
    }

    /// Where the search is with nothing chosen but how the results are
    /// shown, and the zone the visitor's days are in.
    pub fn unfiltered_address(&self) -> String {
        search_address(
            &EventSearch {
                zone: self.zone.clone(),
                display: self.display,
                ..EventSearch::default()
            },
            1,
        )
    }

    /// The start of `date` in the search's zone.
    fn start_of(&self, date: Date) -> Option<Timestamp> {
        let zone = TimeZone::get(&self.zone).ok()?;
        Some(date.to_zoned(zone).ok()?.timestamp())
    }

    /// Today, on the visitor's clocks.
    fn today(&self, now: Timestamp) -> Date {
        let zone = TimeZone::get(&self.zone).unwrap_or(TimeZone::UTC);
        now.to_zoned(zone).date()
    }

    /// The time searched: from the first day wanted to the end of the last,
    /// but from no earlier than now, since what's over isn't listed.
    pub fn span(&self, now: Timestamp) -> Span {
        let Some((first, last)) = self.when.days(self.today(now)) else {
            return Span {
                from: now,
                until: None,
            };
        };
        Span {
            from: self.start_of(first).map_or(now, |start| start.max(now)),
            until: self.start_of(last + 1.day()),
        }
    }

    /// Where the search is narrowed to, if anywhere: near the visitor or
    /// the place they named, or within the state they named. Nowhere when
    /// that place couldn't be found.
    fn area(&self) -> Option<Area> {
        if !self.whereabouts.is_near_somewhere() {
            return None;
        }
        if self.whereabouts == Whereabouts::AtPlace
            && let Some(state) = us_states::named_state(&self.location.name)
        {
            return Some(Area::State(state));
        }
        self.location.point.map(|point| Area::Near {
            longitude: point.longitude,
            latitude: point.latitude,
        })
    }

    /// Whether the search is near somewhere that couldn't be found.
    pub fn place_unknown(&self) -> bool {
        self.whereabouts.is_near_somewhere() && self.area().is_none()
    }

    /// The same search of everything: in all locations, and online. It's
    /// what's shown when there's nothing near.
    fn everywhere(&self) -> EventSearch {
        EventSearch {
            whereabouts: Whereabouts::AllLocations,
            location: Location::default(),
            with_online: true,
            with_anywhere: false,
            ..self.clone()
        }
    }

    /// The same search near a place the visitor has yet to name.
    fn elsewhere(&self) -> EventSearch {
        EventSearch {
            whereabouts: Whereabouts::AtPlace,
            location: Location::default(),
            ..self.clone()
        }
    }

    /// The same search of only what's online.
    fn only_online(&self) -> EventSearch {
        EventSearch {
            whereabouts: Whereabouts::Online,
            location: Location::default(),
            with_online: false,
            with_anywhere: false,
            ..self.clone()
        }
    }

    /// The ways to have the search find more, each with what it adds.
    fn wider(&self) -> Vec<(&'static str, EventSearch)> {
        let mut wider = Vec::new();
        if self.whereabouts != Whereabouts::Online && !self.with_online {
            wider.push((
                "Virtual events",
                EventSearch {
                    with_online: true,
                    ..self.clone()
                },
            ));
        }
        if self.whereabouts.is_near_somewhere() && !self.with_anywhere {
            wider.push((
                "Events you can do anywhere",
                EventSearch {
                    with_anywhere: true,
                    ..self.clone()
                },
            ));
        }
        if self.whereabouts == Whereabouts::Online {
            wider.push(("Events that aren’t virtual", self.everywhere()));
        }
        wider
    }

    /// What's searched besides what's near, as a phrase to follow it.
    pub fn besides_near(&self) -> &'static str {
        match (self.with_online, self.with_anywhere) {
            (false, false) => "",
            (true, false) => ", and virtual events",
            (false, true) => ", and events you can do anywhere",
            (true, true) => ", virtual events, and events you can do anywhere",
        }
    }

    /// Everything after `SELECT …`: the published events with a session in
    /// `span` that match.
    fn push_from_where(&self, qb: &mut QueryBuilder<Sqlite>, span: Span) {
        qb.push(
            " FROM entities e JOIN events ev ON ev.event_id = e.target \
             WHERE e.kind = 'Event' AND e.publish = 1 \
             AND ev.event_id IN (SELECT event_id FROM event_instances WHERE \"end\" >= ",
        );
        qb.push_bind(TimeString::from(span.from));
        if let Some(until) = span.until {
            qb.push(" AND \"begin\" < ");
            qb.push_bind(TimeString::from(until));
        }
        qb.push(")");

        if !self.tag.is_empty() {
            push_tag_condition(qb, "event_tags", "event_id", "ev.event_id", &self.tag);
        }

        match self.whereabouts {
            Whereabouts::Online => push_online_event_condition(qb),
            Whereabouts::AllLocations if self.with_online => {}
            Whereabouts::AllLocations => {
                qb.push(" AND NOT ");
                qb.push(OnlineEvents::Only.test());
            }
            Whereabouts::NearMe | Whereabouts::AtPlace => self.push_near(qb),
        }

        if !self.types.is_empty() {
            qb.push(" AND ev.event_id IN (SELECT a.target FROM choice_assignments a WHERE ");
            for (index, kind) in self.types.iter().enumerate() {
                if index > 0 {
                    qb.push(" OR ");
                }
                qb.push("(a.list = ");
                qb.push_bind(kind.list);
                qb.push(" AND a.value = ");
                qb.push_bind(kind.slug.clone());
                qb.push(")");
            }
            qb.push(")");
        }

        for (list, chosen) in self.picks() {
            push_picks_any(qb, "ev.event_id", list, ValueKey::Slug, chosen);
        }
    }

    /// Narrows to what's held in the search's area, and what's online or can
    /// be done anywhere when that's wanted too. A search with no area isn't
    /// narrowed: nobody knows what would be in it.
    fn push_near(&self, qb: &mut QueryBuilder<Sqlite>) {
        let Some(area) = self.area() else {
            return;
        };

        qb.push(" AND ((");
        match area {
            Area::Near {
                longitude,
                latitude,
            } => {
                qb.push(
                    "((ev.point IS NOT NULL AND NOT (ST_X(ev.point) = 0 AND ST_Y(ev.point) = 0) \
                     AND ST_Distance(ev.point, ",
                );
                push_search_point(qb, latitude, longitude);
                qb.push(", 1) <= ");
                qb.push_bind(NEAR_METRES);
                qb.push(
                    ") OR (ev.regions IS NOT NULL AND ST_Intersects(ST_MakeValid(ev.regions), ",
                );
                push_search_point(qb, latitude, longitude);
                qb.push(") = 1))");
            }
            Area::State(state) => push_in_state(qb, Located::Event, state),
        }
        qb.push(" AND ");
        qb.push(held_somewhere());
        qb.push(")");
        if self.with_online {
            qb.push(" OR ");
            qb.push(OnlineEvents::Joinable.test());
        }
        if self.with_anywhere {
            qb.push(" OR ");
            qb.push(done_anywhere());
        }
        qb.push(")");
    }

    /// Soonest first: by the first session to begin in `span`, then, for an
    /// event only under way by then, by when it ends.
    fn push_order(&self, qb: &mut QueryBuilder<Sqlite>, span: Span) {
        qb.push(
            " ORDER BY (SELECT MIN(i.\"begin\") FROM event_instances i \
             WHERE i.event_id = ev.event_id AND i.\"begin\" >= ",
        );
        qb.push_bind(TimeString::from(span.from));
        if let Some(until) = span.until {
            qb.push(" AND i.\"begin\" < ");
            qb.push_bind(TimeString::from(until));
        }
        qb.push(
            ") IS NULL, (SELECT MIN(i.\"begin\") FROM event_instances i \
             WHERE i.event_id = ev.event_id AND i.\"begin\" >= ",
        );
        qb.push_bind(TimeString::from(span.from));
        if let Some(until) = span.until {
            qb.push(" AND i.\"begin\" < ");
            qb.push_bind(TimeString::from(until));
        }
        qb.push(
            "), (SELECT MIN(i.\"end\") FROM event_instances i \
             WHERE i.event_id = ev.event_id AND i.\"end\" >= ",
        );
        qb.push_bind(TimeString::from(span.from));
        qb.push("), e.target");
    }

    /// How many events are found in `span`, or, on the map, how many of
    /// them it shows.
    async fn count_in(&self, pool: &SqlitePool, span: Span) -> Result<u32, Error> {
        let mut qb = QueryBuilder::new("SELECT COUNT(*)");
        self.push_from_where(&mut qb, span);
        if self.display == Display::Map {
            push_on_the_map(&mut qb);
        }
        let count: i64 = qb.build_query_scalar().fetch_one(pool).await?;
        Ok(u32::try_from(count).unwrap_or(u32::MAX))
    }

    /// Page `page` of the events found in `span`, and how many there are.
    async fn page_in(
        &self,
        pool: &SqlitePool,
        page: u32,
        span: Span,
    ) -> Result<(Vec<Hit>, u32), Error> {
        let total = self.count_in(pool, span).await?;

        let mut qb = QueryBuilder::new("SELECT e.target, e.slug, ev.name");
        self.push_from_where(&mut qb, span);
        self.push_order(&mut qb, span);
        qb.push(" LIMIT ");
        qb.push_bind(i64::from(PAGE_SIZE));
        qb.push(" OFFSET ");
        qb.push_bind(i64::from(page.max(1) - 1) * i64::from(PAGE_SIZE));

        let hits = qb
            .build()
            .fetch_all(pool)
            .await?
            .into_iter()
            .map(|row| Hit {
                kind: HitKind::Event,
                target: row.get("target"),
                slug: row.get("slug"),
                name: row.get("name"),
            })
            .collect();

        Ok((hits, total))
    }

    /// Every event found in `span` that's on the map, for the map to show.
    async fn mapped_in(&self, pool: &SqlitePool, span: Span) -> Result<Vec<MapEvent>, Error> {
        let mut qb = QueryBuilder::new(
            "SELECT e.slug, ev.name, ST_X(ev.point) AS longitude, ST_Y(ev.point) AS latitude",
        );
        self.push_from_where(&mut qb, span);
        push_on_the_map(&mut qb);
        self.push_order(&mut qb, span);

        Ok(qb
            .build()
            .fetch_all(pool)
            .await?
            .into_iter()
            .map(|row| MapEvent {
                name: row.get("name"),
                link: crate::event::detail::path(row.get("slug")),
                longitude: row.get("longitude"),
                latitude: row.get("latitude"),
            })
            .collect())
    }
}

/// Narrow to the events the map can show: those held at a point.
fn push_on_the_map(qb: &mut QueryBuilder<Sqlite>) {
    qb.push(" AND ev.point IS NOT NULL AND NOT (ST_X(ev.point) = 0 AND ST_Y(ev.point) = 0) AND ");
    qb.push(held_somewhere());
}

/// What a search shows, and what else is offered beside it.
#[derive(Debug)]
struct Found {
    /// Whether the search is near somewhere with nothing to show, or
    /// somewhere that couldn't be found, so that what's shown is
    /// [`EventSearch::everywhere`]'s.
    nothing_near: bool,

    /// How many events there are to show.
    total: u32,
    page: u32,

    /// The events listed, as cards, or on the map.
    hits: Vec<Hit>,
    mapped: Vec<MapEvent>,

    offers: Vec<Offer>,
}

/// Another search, offered beside the one that was made, and how many events
/// it would add to what's shown, or narrow it to.
#[derive(Debug, PartialEq, Eq)]
struct Offer {
    label: &'static str,
    address: String,
    count: u32,
}

impl Found {
    /// What `search` shows on page `page`.
    async fn of(
        pool: &SqlitePool,
        search: &EventSearch,
        page: u32,
        span: Span,
    ) -> Result<Found, Error> {
        let nothing_near = search.whereabouts.is_near_somewhere()
            && (search.place_unknown() || search.count_in(pool, span).await? == 0);
        let shown = if nothing_near {
            search.everywhere()
        } else {
            search.clone()
        };

        let (hits, mapped, total, page) = match shown.display {
            Display::Cards => {
                let (hits, total) = shown.page_in(pool, page, span).await?;
                (hits, Vec::new(), total, page)
            }
            Display::Map => {
                let mapped = shown.mapped_in(pool, span).await?;
                let total = u32::try_from(mapped.len()).unwrap_or(u32::MAX);
                (Vec::new(), mapped, total, 1)
            }
        };

        let mut offers = Vec::new();
        if nothing_near {
            let online = search.only_online();
            let count = online.count_in(pool, span).await?;
            if (1..total).contains(&count) {
                offers.push(Offer {
                    label: "Only virtual events",
                    address: search_address(&online, 1),
                    count,
                });
            }
        } else {
            for (label, wider) in search.wider() {
                let more = wider.count_in(pool, span).await?.saturating_sub(total);
                if more > 0 {
                    offers.push(Offer {
                        label,
                        address: search_address(&wider, 1),
                        count: more,
                    });
                }
            }
        }

        Ok(Found {
            nothing_near,
            total,
            page,
            hits,
            mapped,
            offers,
        })
    }
}

/// The link that has the visitor name a place: to the form's own location
/// box (js/finder.js), or without scripts to a search that asks for one.
#[derive(TemplateOnce, Clone)]
#[template(path = "finder/change_location.stpl.html")]
struct ChangeLocation {
    address: String,

    /// Whether the place searched is our guess at where the visitor is.
    guessed: bool,
}

/// The Event Finder page.
#[handler]
pub async fn event_finder(
    req: &Request,
    RealIp(client_ip): RealIp,
    Authenticated(user_info): Authenticated,
    device: Device,
    interaction: Interaction,
    hit: crate::request_kind::Hit,
) -> poem::Result<Response> {
    let params = FinderParams::parse(req.uri().query().unwrap_or_default());
    let lists = ChoiceLists::load().await.map_err(internal)?;
    let mut search = EventSearch::of(&params, &lists);
    search.location = whereabouts_located(&search, client_ip, somebody_asked(hit.kind())).await;

    let now = Timestamp::now();
    let today = search.today(now);
    let span = search.span(now);
    let found = Found::of(db(), &search, params.page(), span)
        .await
        .map_err(internal)?;
    let cards = cards(&found.hits).await.map_err(internal)?;

    if !req.headers().contains_key("HX-Request") {
        let logged = FinderQuery {
            location: search.location.name.clone(),
            longitude: search.location.longitude(),
            latitude: search.location.latitude(),
            tag: search.tag.clone(),
            topic: search.topics.clone(),
            audience: search.ages.clone(),
            projects: false,
            ..FinderQuery::default()
        };
        let days = search.when.days(today);
        SearchLog {
            query: &logged,
            lists: &lists,
            user_id: user_info.as_ref().map(|user| user.user_id),
            device: &device,
            interaction: &interaction,
            page: found.page,
            // What the search itself found, which nothing shown in its
            // place is.
            total: if found.nothing_near { 0 } else { found.total },
            location_type: Some(search.whereabouts.param().to_owned()),
            event_start: days.map(|(first, _)| first.to_string()),
            event_end: days.map(|(_, last)| last.to_string()),
            show_past: false,
        }
        .send();
    }

    let content = page_content(search, &lists, found, cards, now).map_err(internal)?;
    let head = PageHead {
        title: "Event Finder".to_owned(),
        description: "Find upcoming citizen science events, online and near you.".to_owned(),
        image: String::new(),
        canonical: format!("https://{}{PATH}", env!("DOMAIN")),
        markdown: None,
        structured_data: None,
    };

    page_response(
        content,
        Head::default().with_geosearch(),
        head,
        PATH.to_owned(),
        user_info,
    )
    .await
    .map_err(internal)
}

fn internal(e: impl std::fmt::Display) -> poem::Error {
    poem::Error::from_string(e.to_string(), StatusCode::INTERNAL_SERVER_ERROR)
}

/// The page for `search`, showing what was found, its `cards` made.
fn page_content(
    search: EventSearch,
    lists: &ChoiceLists,
    found: Found,
    cards: Vec<Card>,
    now: Timestamp,
) -> Result<EventFinder, Error> {
    let today = search.today(now);
    let span = search.span(now);
    Ok(EventFinder {
        chips: chips(&search, lists),
        pager: (search.display == Display::Cards)
            .then(|| {
                Pager::new(found.page, found.total, PAGE_SIZE, |number| {
                    search_address(&search, number)
                })
            })
            .flatten(),
        type_groups: type_groups(lists, &search),
        months: Month::offered(today, search.when.month()),
        mapped: serde_json::to_string(&found.mapped)?.replace("</", "<\\/"),
        change_location: ChangeLocation {
            address: search_address(&search.elsewhere(), 1),
            guessed: search.whereabouts == Whereabouts::NearMe && !search.place_unknown(),
        },
        search,
        nothing_near: found.nothing_near,
        offers: found.offers,
        page: found.page,
        total: found.total,
        cards,
        from: span.from,
        geosearch_key: env!("GEOSEARCH_KEY"),
    })
}

/// Whether somebody may see the answer to a request, so that where they are
/// matters. A crawler is shown events in all locations.
fn somebody_asked(kind: RequestKind) -> bool {
    match kind {
        RequestKind::Click | RequestKind::Prefetch => true,
        RequestKind::Probe | RequestKind::Embed | RequestKind::Automated => false,
    }
}

/// Where the search's whereabouts are: the visitor's surroundings, by
/// their network address, when `locate` says to look, or the place they
/// named, looked up.
async fn whereabouts_located(
    search: &EventSearch,
    client_ip: Option<IpAddr>,
    locate: bool,
) -> Location {
    match search.whereabouts {
        Whereabouts::NearMe if locate => location::visitor(client_ip).await,
        Whereabouts::AtPlace => {
            location::resolve(
                &search.location.name,
                search.location.longitude(),
                search.location.latitude(),
            )
            .await
        }
        Whereabouts::NearMe | Whereabouts::AllLocations | Whereabouts::Online => {
            Location::default()
        }
    }
}

/// The event types the form offers, under the question each list answers:
/// every value an organizer may choose ([`type_is_chosen`]) that isn't
/// retired, and any other the search asked for. Only the lists that offer
/// any.
fn type_groups(lists: &ChoiceLists, search: &EventSearch) -> Vec<TypeGroup> {
    TYPE_LISTS
        .into_iter()
        .map(|list| TypeGroup {
            legend: list.heading(),
            name: choice_param(list),
            offered: lists
                .get(list)
                .iter()
                .filter(|value| {
                    (value.deprecated.is_none() && type_is_chosen(value))
                        || search
                            .types
                            .iter()
                            .any(|kind| kind.list == list && kind.slug == value.slug)
                })
                .map(|value| (value.slug.clone(), value.shown_name().to_owned()))
                .collect(),
            chosen: search
                .types
                .iter()
                .filter(|kind| kind.list == list)
                .map(|kind| kind.slug.clone())
                .collect(),
        })
        .filter(|group| !group.offered.is_empty())
        .collect()
}

/// One list of event types the form offers.
pub struct TypeGroup {
    pub legend: &'static str,
    pub name: &'static str,

    /// Slug and name of each value offered.
    pub offered: Vec<(String, String)>,
    pub chosen: Vec<String>,
}

/// Where page `page` of the search is.
fn search_address(search: &EventSearch, page: u32) -> String {
    let mut params = search.params();
    if page > 1 {
        params.push(("page", page.to_string()));
    }
    address(PATH, &params)
}

/// A chip for each filter `search` found the events with.
fn chips(search: &EventSearch, lists: &ChoiceLists) -> Vec<Chip> {
    let mut chips = Vec::new();
    let mut add = |label: String, without: EventSearch| {
        chips.push(Chip {
            label,
            address: search_address(&without, 1),
        });
    };

    let whereabouts = match search.whereabouts {
        Whereabouts::NearMe => None,
        Whereabouts::AllLocations => Some("All locations".to_owned()),
        Whereabouts::Online => Some("Virtual only".to_owned()),
        Whereabouts::AtPlace if search.location.name.is_empty() => None,
        Whereabouts::AtPlace => Some(capitalized(&search.location.nearness())),
    };
    if let Some(label) = whereabouts {
        add(
            label,
            EventSearch {
                whereabouts: Whereabouts::default(),
                location: Location::default(),
                ..search.clone()
            },
        );
    }

    if search.with_online {
        add(
            "Virtual events too".to_owned(),
            EventSearch {
                with_online: false,
                ..search.clone()
            },
        );
    }

    if search.with_anywhere {
        add(
            "Events you can do anywhere too".to_owned(),
            EventSearch {
                with_anywhere: false,
                ..search.clone()
            },
        );
    }

    if search.when != When::Any {
        add(
            search.when.label(),
            EventSearch {
                when: When::Any,
                ..search.clone()
            },
        );
    }

    for kind in &search.types {
        let named = lists
            .get(kind.list)
            .iter()
            .find(|value| value.slug == kind.slug);
        let Some(value) = named else { continue };
        let mut without = search.clone();
        without.types.retain(|other| other != kind);
        add(value.shown_name().to_owned(), without);
    }

    for (list, chosen) in search.picks() {
        for slug in chosen {
            let named = lists.get(list).iter().find(|value| value.slug == *slug);
            if let Some(value) = named {
                add(value.name.clone(), search.without_pick(list, slug));
            }
        }
    }

    if !search.tag.is_empty() {
        add(
            format!("Tag: {}", search.tag),
            EventSearch {
                tag: String::new(),
                ..search.clone()
            },
        );
    }

    chips
}

/// `phrase`, to begin with.
fn capitalized(phrase: &str) -> String {
    let mut letters = phrase.chars();
    match letters.next() {
        Some(first) => first.to_uppercase().chain(letters).collect(),
        None => String::new(),
    }
}

#[derive(TemplateOnce)]
#[template(path = "finder/events.stpl.html")]
struct EventFinder {
    /// The search made. When there's nothing near, the events are what
    /// [`EventSearch::everywhere`] finds instead.
    search: EventSearch,
    nothing_near: bool,

    /// What else could be searched.
    offers: Vec<Offer>,
    change_location: ChangeLocation,

    page: u32,
    total: u32,
    cards: Vec<Card>,
    chips: Vec<Chip>,
    pager: Option<Pager>,

    /// The event types offered, under the question each list answers.
    type_groups: Vec<TypeGroup>,

    /// The months offered by name.
    months: Vec<Month>,

    /// The events on the map, as JSON for its script.
    mapped: String,

    /// From when the events were searched.
    from: Timestamp,

    geosearch_key: &'static str,
}

impl EventFinder {
    /// The picks the form doesn't offer, each as its parameter and value.
    fn kept_picks(&self) -> impl Iterator<Item = (&'static str, &String)> {
        self.search
            .picks()
            .into_iter()
            .flat_map(|(list, chosen)| chosen.iter().map(move |slug| (choice_param(list), slug)))
    }

    /// The results' cards, each told apart by its place on the page.
    fn finder_cards(&self) -> impl Iterator<Item = FinderCard<'_>> {
        self.cards
            .iter()
            .enumerate()
            .map(|(index, card)| FinderCard {
                card,
                index,
                in_event_finder: true,
                from: self.from,
            })
    }

    /// What the location box holds: the place searched at, if that's where.
    fn location_box(&self) -> (&str, Option<f64>, Option<f64>) {
        if self.search.whereabouts == Whereabouts::AtPlace {
            (
                &self.search.location.name,
                self.search.location.longitude(),
                self.search.location.latitude(),
            )
        } else {
            ("", None, None)
        }
    }
}

#[cfg(test)]
mod tests;
