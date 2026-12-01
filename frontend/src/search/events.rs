//! The Event Finder, at `/events`, as orrery's (`src/finder/events.rs`
//! there): the upcoming events, searched by where they're held (anywhere,
//! online, near the visitor, or at a place), when, and what type, with the
//! results as cards or on a map.
//!
//! The types an address asks for are given by list (`format`, `venue`,
//! `program`, by slug), since a slug names a value only within its list;
//! orrery's `type`, an orrery id or a name, is read too, so that its links
//! ask for the same here.

use std::net::IpAddr;

use anyhow::Error;
use common::{message::user::UserInfo, shared::db, timestring::TimeString};
use jiff::{Timestamp, ToSpan, civil::Date, tz::TimeZone};
use poem::{Request, Response, handler, http::StatusCode, web::RealIp};
use sailfish::TemplateOnce;
use serde::Serialize;
use sqlx::{QueryBuilder, Row, Sqlite, SqlitePool};

use super::{
    card::{Card, FinderCard, cards},
    location::{self, Location},
    pager::Pager,
    params::FinderParams,
    query::{
        Hit, HitKind, Located, coordinate, push_in_state, push_online_event_condition,
        push_search_point, push_tag_condition,
    },
    view::{Chip, SearchLog, address},
};
use crate::{
    choice::{ChoiceList, ChoiceLists, ChoiceValue},
    component::{
        Head,
        detail_page::{PageHead, page_response},
    },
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

/// The lists of event types, in the order the form offers them, and the
/// parameter each list's values are given as.
const TYPE_LISTS: [(ChoiceList, &str); 3] = [
    (ChoiceList::EventFormat, "format"),
    (ChoiceList::EventVenue, "venue"),
    (ChoiceList::EventProgram, "program"),
];

/// Where the visitor wants events held.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Whereabouts {
    #[default]
    Anywhere,
    Online,

    /// Near the visitor, by their network address, which never asks them.
    NearMe,

    /// At a place they name.
    AtPlace,
}

impl Whereabouts {
    pub const ALL: [Whereabouts; 4] = [
        Whereabouts::Anywhere,
        Whereabouts::Online,
        Whereabouts::NearMe,
        Whereabouts::AtPlace,
    ];

    fn from_param(param: &str) -> Option<Whereabouts> {
        Whereabouts::ALL
            .into_iter()
            .find(|whereabouts| whereabouts.param() == param)
    }

    pub fn param(self) -> &'static str {
        match self {
            Whereabouts::Anywhere => "any",
            Whereabouts::Online => "online",
            Whereabouts::NearMe => "near",
            Whereabouts::AtPlace => "place",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Whereabouts::Anywhere => "Events anywhere",
            Whereabouts::Online => "Only online events",
            Whereabouts::NearMe => "Near my current location",
            Whereabouts::AtPlace => "At a location",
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

    /// The first and last days searched, both included.
    pub from: Option<Date>,
    pub until: Option<Date>,

    /// The time zone the days are days in.
    pub zone: String,

    pub types: Vec<EventType>,
    pub tag: String,
    pub display: Display,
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
    /// `online` and `place` are how orrery's Vue finder's addresses asked,
    /// which links still use.
    pub fn of(params: &FinderParams, lists: &ChoiceLists) -> EventSearch {
        let given = params.last("where").unwrap_or_default();
        let mut whereabouts = Whereabouts::from_param(given).unwrap_or_default();
        let mut location = params.last("location").unwrap_or_default().to_owned();
        if given.is_empty() {
            if params.all("online").next().is_some() {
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
        for (list, name) in TYPE_LISTS {
            for given in params
                .all(name)
                .map(str::trim)
                .filter(|given| !given.is_empty())
            {
                let slug = lists
                    .get(list)
                    .iter()
                    .find(|value| value.slug == given)
                    .map_or_else(|| given.to_owned(), |value| value.slug.clone());
                add(EventType { list, slug });
            }
        }
        for given in params
            .all("type")
            .map(str::trim)
            .filter(|given| !given.is_empty())
        {
            let named = TYPE_LISTS.into_iter().find_map(|(list, _)| {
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
        let date = |name: &str| {
            params
                .last(name)
                .and_then(|given| given.parse::<Date>().ok())
        };

        EventSearch {
            whereabouts,
            location: Location {
                name: location,
                point: coordinate(params.last("longitude"))
                    .zip(coordinate(params.last("latitude")))
                    .map(|(longitude, latitude)| common::message::location::Point {
                        latitude,
                        longitude,
                    }),
            },
            from: date("from"),
            until: date("until"),
            zone,
            types,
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
        if self.whereabouts != Whereabouts::Anywhere {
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
        for (name, date) in [("from", self.from), ("until", self.until)] {
            if let Some(date) = date {
                params.push((name, date.to_string()));
            }
        }
        if (self.from.is_some() || self.until.is_some()) && self.zone != DEFAULT_ZONE {
            params.push(("tz", self.zone.clone()));
        }
        for (list, name) in TYPE_LISTS {
            params.extend(
                self.types
                    .iter()
                    .filter(|kind| kind.list == list)
                    .map(|kind| (name, kind.slug.clone())),
            );
        }
        if !self.tag.is_empty() {
            params.push(("tag", self.tag.clone()));
        }
        if self.display == Display::Map {
            params.push(("map", String::new()));
        }
        params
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

    /// When the search starts: the first day's start, else now.
    pub fn start(&self, now: Timestamp) -> Timestamp {
        self.from
            .and_then(|date| self.start_of(date))
            .unwrap_or(now)
    }

    /// When the search ends, if the visitor said: the last day's end.
    fn end(&self) -> Option<Timestamp> {
        let next = self.until?.checked_add(1.day()).ok()?;
        self.start_of(next)
    }

    /// Where the search is narrowed to, if anywhere: near the visitor or
    /// the place they named, or within the state they named. Nowhere when
    /// that place couldn't be found.
    fn area(&self) -> Option<Area> {
        match self.whereabouts {
            Whereabouts::Anywhere | Whereabouts::Online => None,
            Whereabouts::NearMe | Whereabouts::AtPlace => {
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
        }
    }

    /// Whether the visitor asked for somewhere that couldn't be found, so
    /// that the events listed are from anywhere.
    pub fn place_unknown(&self) -> bool {
        matches!(self.whereabouts, Whereabouts::NearMe | Whereabouts::AtPlace)
            && self.area().is_none()
    }

    /// Everything after `SELECT …`: the published events with a session
    /// from `from` (and until the search's end) that match.
    fn push_from_where(&self, qb: &mut QueryBuilder<Sqlite>, from: &TimeString) {
        qb.push(
            " FROM entities e JOIN events ev ON ev.event_id = e.target \
             WHERE e.kind = 'Event' AND e.publish = 1 \
             AND ev.event_id IN (SELECT event_id FROM event_instances WHERE \"end\" >= ",
        );
        qb.push_bind(from.clone());
        if let Some(until) = self.end() {
            qb.push(" AND \"begin\" < ");
            qb.push_bind(TimeString::from(until));
        }
        qb.push(")");

        if !self.tag.is_empty() {
            push_tag_condition(qb, "event_tags", "event_id", "ev.event_id", &self.tag);
        }

        if self.whereabouts == Whereabouts::Online {
            push_online_event_condition(qb);
        }

        match self.area() {
            Some(Area::Near {
                longitude,
                latitude,
            }) => {
                qb.push(
                    " AND ((ev.point IS NOT NULL AND NOT (ST_X(ev.point) = 0 AND ST_Y(ev.point) = 0) \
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
            Some(Area::State(state)) => {
                qb.push(" AND ");
                push_in_state(qb, Located::Event, state);
            }
            None => {}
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
    }

    /// Soonest first: by the first session to begin from `from`, then, for
    /// an event only under way by then, by when it ends.
    fn push_order(&self, qb: &mut QueryBuilder<Sqlite>, from: &TimeString) {
        qb.push(
            " ORDER BY (SELECT MIN(i.\"begin\") FROM event_instances i \
             WHERE i.event_id = ev.event_id AND i.\"begin\" >= ",
        );
        qb.push_bind(from.clone());
        if let Some(until) = self.end() {
            qb.push(" AND i.\"begin\" < ");
            qb.push_bind(TimeString::from(until));
        }
        qb.push(
            ") IS NULL, (SELECT MIN(i.\"begin\") FROM event_instances i \
             WHERE i.event_id = ev.event_id AND i.\"begin\" >= ",
        );
        qb.push_bind(from.clone());
        if let Some(until) = self.end() {
            qb.push(" AND i.\"begin\" < ");
            qb.push_bind(TimeString::from(until));
        }
        qb.push(
            "), (SELECT MIN(i.\"end\") FROM event_instances i \
             WHERE i.event_id = ev.event_id AND i.\"end\" >= ",
        );
        qb.push_bind(from.clone());
        qb.push("), e.target");
    }

    /// Page `page` of the events found from `from`, and how many there are.
    pub async fn page(&self, page: u32, from: Timestamp) -> Result<(Vec<Hit>, u32), Error> {
        self.page_in(db(), page, from).await
    }

    async fn page_in(
        &self,
        pool: &SqlitePool,
        page: u32,
        from: Timestamp,
    ) -> Result<(Vec<Hit>, u32), Error> {
        let from = TimeString::from(from);

        let mut count = QueryBuilder::new("SELECT COUNT(*)");
        self.push_from_where(&mut count, &from);
        let total: i64 = count.build().fetch_one(pool).await?.get(0);

        let mut qb = QueryBuilder::new("SELECT e.target, e.slug, ev.name");
        self.push_from_where(&mut qb, &from);
        self.push_order(&mut qb, &from);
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

        Ok((hits, u32::try_from(total).unwrap_or(u32::MAX)))
    }

    /// Every event found from `from` that's on the map, for the map to show.
    pub async fn mapped(&self, from: Timestamp) -> Result<Vec<MapEvent>, Error> {
        self.mapped_in(db(), from).await
    }

    async fn mapped_in(&self, pool: &SqlitePool, from: Timestamp) -> Result<Vec<MapEvent>, Error> {
        let from = TimeString::from(from);

        let mut qb = QueryBuilder::new(
            "SELECT e.slug, ev.name, ST_X(ev.point) AS longitude, ST_Y(ev.point) AS latitude",
        );
        self.push_from_where(&mut qb, &from);
        qb.push(" AND ev.point IS NOT NULL AND NOT (ST_X(ev.point) = 0 AND ST_Y(ev.point) = 0)");
        self.push_order(&mut qb, &from);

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

/// The Event Finder page.
#[handler]
pub async fn event_finder(
    req: &Request,
    RealIp(client_ip): RealIp,
    Authenticated(user_info): Authenticated,
    device: Device,
    interaction: Interaction,
) -> poem::Result<Response> {
    let params = FinderParams::parse(req.uri().query().unwrap_or_default());
    let lists = ChoiceLists::load().await.map_err(internal)?;
    let mut search = EventSearch::of(&params, &lists);
    search.location = whereabouts_located(&search, client_ip).await;

    let now = Timestamp::now();
    let from = search.start(now);
    let (cards, total, page, mapped) = match search.display {
        Display::Cards => {
            let page = params.page();
            let (hits, total) = search.page(page, from).await.map_err(internal)?;
            let cards = cards(&hits).await.map_err(internal)?;
            (cards, total, page, Vec::new())
        }
        Display::Map => {
            let mapped = search.mapped(from).await.map_err(internal)?;
            let total = u32::try_from(mapped.len()).unwrap_or(u32::MAX);
            (Vec::new(), total, 1, mapped)
        }
    };

    if !req.headers().contains_key("HX-Request") {
        let logged = FinderQuery {
            location: search.location.name.clone(),
            longitude: search.location.longitude(),
            latitude: search.location.latitude(),
            tag: search.tag.clone(),
            projects: false,
            ..FinderQuery::default()
        };
        let day = |date: Option<Date>| date.map(|date| date.to_string());
        SearchLog {
            query: &logged,
            lists: &lists,
            user_id: user_info.as_ref().map(|user| user.user_id),
            device: &device,
            interaction: &interaction,
            page,
            total,
            location_type: Some(search.whereabouts.param().to_owned()),
            event_start: day(search.from),
            event_end: day(search.until),
            show_past: false,
        }
        .send();
    }

    let content = EventFinder {
        chips: chips(&search, &lists),
        pager: (search.display == Display::Cards)
            .then(|| {
                Pager::new(page, total, PAGE_SIZE, |number| {
                    search_address(&search, number)
                })
            })
            .flatten(),
        type_groups: type_groups(&lists, &search),
        // As the `/staff` routes the link leads to are gated.
        staff: user_info.as_ref().is_some_and(|user| user.is_staff()),
        mapped: serde_json::to_string(&mapped)
            .map_err(internal)?
            .replace("</", "<\\/"),
        search,
        page,
        total,
        cards,
        from,
        geosearch_key: env!("GEOSEARCH_KEY"),
    };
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

/// Where the search's whereabouts are: the visitor's surroundings, by
/// their network address, or the place they named, looked up.
async fn whereabouts_located(search: &EventSearch, client_ip: Option<IpAddr>) -> Location {
    match search.whereabouts {
        Whereabouts::NearMe => location::visitor(client_ip).await,
        Whereabouts::AtPlace => {
            location::resolve(
                &search.location.name,
                search.location.longitude(),
                search.location.latitude(),
            )
            .await
        }
        Whereabouts::Anywhere | Whereabouts::Online => Location::default(),
    }
}

/// The event types the form offers, under the question each list answers:
/// every value not retired, and any retired one the search asked for. Only
/// the lists that offer any.
fn type_groups(lists: &ChoiceLists, search: &EventSearch) -> Vec<TypeGroup> {
    TYPE_LISTS
        .into_iter()
        .map(|(list, name)| TypeGroup {
            legend: list.heading(),
            name,
            offered: lists
                .get(list)
                .iter()
                .filter(|value| {
                    value.deprecated.is_none()
                        || search
                            .types
                            .iter()
                            .any(|kind| kind.list == list && kind.slug == value.slug)
                })
                .map(|value| (value.slug.clone(), value.name.clone()))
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

/// A day as a chip names it: "Dec 1, 2026".
fn chip_day(date: Date) -> String {
    date.strftime("%b %-d, %Y").to_string()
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
        Whereabouts::Anywhere => None,
        Whereabouts::Online => Some("Online".to_owned()),
        Whereabouts::NearMe => Some("Near me".to_owned()),
        Whereabouts::AtPlace if search.location.name.is_empty() => None,
        Whereabouts::AtPlace => Some(match us_states::named_state(&search.location.name) {
            Some(_) => format!("In {}", search.location.name),
            None => format!("Near {}", search.location.name),
        }),
    };
    if let Some(label) = whereabouts {
        add(
            label,
            EventSearch {
                whereabouts: Whereabouts::Anywhere,
                location: Location::default(),
                ..search.clone()
            },
        );
    }

    let days = match (search.from, search.until) {
        (Some(from), Some(until)) if from == until => Some(format!("On {}", chip_day(from))),
        (Some(from), Some(until)) => Some(format!("{} – {}", chip_day(from), chip_day(until))),
        (Some(from), None) => Some(format!("From {}", chip_day(from))),
        (None, Some(until)) => Some(format!("Until {}", chip_day(until))),
        (None, None) => None,
    };
    if let Some(label) = days {
        add(
            label,
            EventSearch {
                from: None,
                until: None,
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
        add(value.name.clone(), without);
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

#[derive(TemplateOnce)]
#[template(path = "finder/events.stpl.html")]
struct EventFinder {
    search: EventSearch,
    page: u32,
    total: u32,
    cards: Vec<Card>,
    chips: Vec<Chip>,
    pager: Option<Pager>,

    /// The event types offered, under the question each list answers.
    type_groups: Vec<TypeGroup>,

    /// Whether the visitor is staff, who may download the events.
    staff: bool,

    /// The events on the map, as JSON for its script.
    mapped: String,

    /// From when the events were searched.
    from: Timestamp,

    geosearch_key: &'static str,
}

impl EventFinder {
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
