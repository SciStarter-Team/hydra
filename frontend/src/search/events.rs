//! The Event Finder, at `/events`, as orrery's (`src/finder/events.rs`
//! there): the upcoming events, searched by where they're held (near the
//! visitor, near a place, or in all locations), when, and what type, with
//! the results as cards or on a map.
//!
//! It opens with what's near the visitor, as far as their network address
//! tells. The cards come in lists ([`Section`]): what's held there, then
//! what can be done anywhere, then what's virtual. Each starts short, and
//! leads to the whole of it. A search near somewhere that couldn't be found
//! shows all locations instead, and says so.
//!
//! The types an address asks for are given by list (`format`, `venue`,
//! `program`, by slug), since a slug names a value only within its list;
//! orrery's `type`, an orrery id or a name, is read too, so that its links
//! ask for the same here. A type orrery merged into another asks for the
//! one it became. The topics are given as the Project Finder's are, and
//! offered as its are. An event's ages aren't searched by
//! ([`crate::audience::ages_asked`]): an old address's `audience` is let
//! go.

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
        Hit, HitKind, OnlineEvents, Tier, coordinate, done_anywhere, held_somewhere,
        push_in_regions, push_matched_table, push_not_off_topic, push_search_point,
        push_tag_condition,
    },
    relevance::{self, Judge},
    view::{Chip, ChoiceChecks, SearchLog, address},
    when::When,
    words,
};
use crate::{
    catalogue::EVENTS,
    choice::{ChoiceList, ChoiceLists, ChoiceValue, OrreryValue, ValueKey, push_picks_any},
    component::{
        Head,
        detail_page::{PageHead, page_response},
    },
    geocode::us_states::{self, UsState},
    middleware::{
        analytics::{Device, Interaction},
        authorization::Authenticated,
    },
    number::thousands,
    search::query::FinderQuery,
};

/// Where the finder is.
pub const PATH: &str = "/events";

/// How many events make a page: twelve fill every row of the grid, in
/// one, two or three columns.
pub const PAGE_SIZE: u32 = 12;

/// How many events each list starts with, when there's more than one: whole
/// rows of the grid, as [`PAGE_SIZE`] is.
const PREVIEW_SIZE: u32 = 6;

/// How near a place an event has to be to count as near it: 50 miles, as
/// orrery's has it.
const NEAR_METRES: f64 = 80_467.2;

/// The zone a date is read in when the visitor's browser didn't say theirs.
const DEFAULT_ZONE: &str = "UTC";

/// The lists of event types an address may ask for.
const TYPE_LISTS: [ChoiceList; 3] = [
    ChoiceList::EventFormat,
    ChoiceList::EventVenue,
    ChoiceList::EventProgram,
];

/// The lists of event types the form offers, in its order. The kind of venue
/// isn't offered (Darlene, 2026-12-04), though an address that asks for one
/// is still searched by it.
const OFFERED_TYPE_LISTS: [ChoiceList; 2] = [ChoiceList::EventFormat, ChoiceList::EventProgram];

/// Who the visitor wants events for.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Who {
    #[default]
    All,

    /// Open to everyone.
    Everyone,

    /// For specific audiences, whichever ([`crate::audience`]).
    Group,
}

impl Who {
    pub const ALL: [Who; 3] = [Who::All, Who::Everyone, Who::Group];

    /// The one `param` names; the default for any other.
    fn from_param(param: &str) -> Who {
        Who::ALL
            .into_iter()
            .find(|who| who.param() == param)
            .unwrap_or_default()
    }

    pub fn param(self) -> &'static str {
        match self {
            Who::All => "",
            Who::Everyone => "everyone",
            Who::Group => "group",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Who::All => "All events",
            Who::Everyone => "Open to everyone",
            Who::Group => "For specific audiences",
        }
    }
}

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

    /// In person, in all locations: what's held anywhere, and what can be
    /// done wherever the visitor is, but nothing virtual.
    InPerson,
}

impl Whereabouts {
    /// In the order the form offers them (Darlene's Event Finder
    /// simplification, Dec 2026).
    pub const ALL: [Whereabouts; 5] = [
        Whereabouts::AllLocations,
        Whereabouts::NearMe,
        Whereabouts::Online,
        Whereabouts::InPerson,
        Whereabouts::AtPlace,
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
            Whereabouts::InPerson => "in-person",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Whereabouts::AllLocations => "All locations",
            Whereabouts::Online => "Virtual only",
            Whereabouts::NearMe => "Near me",
            Whereabouts::AtPlace => "Other location…",
            Whereabouts::InPerson => "In person anywhere",
        }
    }

    /// Whether it's near somewhere in particular.
    pub fn is_near_somewhere(self) -> bool {
        match self {
            Whereabouts::NearMe | Whereabouts::AtPlace => true,
            Whereabouts::AllLocations | Whereabouts::Online | Whereabouts::InPerson => false,
        }
    }
}

/// One of the lists the events found are shown in. Every event found is in
/// exactly one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Section {
    /// Held where the search is, whether or not people can also join online.
    Held,

    /// Done wherever people are, with no way to join online.
    Anywhere,

    /// Joined online, and not held where the search is.
    Virtual,
}

impl Section {
    /// In the order the page shows them.
    const ALL: [Section; 3] = [Section::Held, Section::Anywhere, Section::Virtual];

    fn from_param(param: &str) -> Option<Section> {
        Section::ALL
            .into_iter()
            .find(|section| section.param() == param)
    }

    pub fn param(self) -> &'static str {
        match self {
            Section::Held => "in-person",
            Section::Anywhere => "anywhere",
            Section::Virtual => "virtual",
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
    /// Words the events have to have, as the Project Finder's phrase.
    pub phrase: String,

    pub whereabouts: Whereabouts,

    /// The place searched near or at.
    pub location: Location,

    /// The one list wanted, whole, or none for the start of each.
    pub only: Option<Section>,

    pub when: When,

    /// The time zone the days are days in.
    pub zone: String,

    pub who: Who,

    pub types: Vec<EventType>,

    /// The slugs of the topics asked for.
    pub topics: Vec<String>,
    pub tag: String,
    pub display: Display,

    /// The events left out, as found only through their descriptions and
    /// judged not about the phrase ([`EventSearch::judged`]), by id. Its
    /// addresses don't carry it.
    pub off_topic: Vec<String>,
}

/// The time a search covers: from `from`, through the `days` wanted, or on
/// without end.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Span {
    pub from: Timestamp,
    pub days: Option<WantedDays>,
}

/// The days a search wants, on the visitor's clocks. A session held at
/// given hours is in them when it begins before `until`, the midnight after
/// the last; an all-day session, when its own days and these meet, since
/// its days are the same for every visitor
/// ([`crate::event::session::SessionDays`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WantedDays {
    pub first: jiff::civil::Date,
    pub last: jiff::civil::Date,
    pub until: Timestamp,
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
    /// `online`, present with any value or none and without `where`, asks for
    /// online events and nothing else, as orrery's Vue finder's addresses
    /// asked, which links still use, as they do `place`. So does the retired
    /// type Online ([`OrreryValue::EVENT_ONLINE`]), which is never a type
    /// searched for, as orrery's finder reads it.
    pub fn of(params: &FinderParams, lists: &ChoiceLists) -> EventSearch {
        // A type orrery merged into another asks for the one it became
        // ([`ChoiceLists::merged_into`]), as older links name it.
        let mut types: Vec<EventType> = Vec::new();
        let mut add = |kind: EventType| {
            let into = lists
                .get(kind.list)
                .iter()
                .find(|value| value.slug == kind.slug)
                .and_then(|value| lists.merged_into(value));
            let kind = match into {
                Some(into) => EventType {
                    list: into.list,
                    slug: into.slug.clone(),
                },
                None => kind,
            };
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
        let retired = |kind: &EventType| {
            lists
                .get(kind.list)
                .iter()
                .any(|value| value.slug == kind.slug && OrreryValue::EVENT_ONLINE.is(value))
        };
        let online_type = types.iter().any(retired);
        types.retain(|kind| !retired(kind));

        let given = params.last("where").unwrap_or_default();
        let mut whereabouts = Whereabouts::from_param(given).unwrap_or_default();
        let mut location = params.last("location").unwrap_or_default().to_owned();
        if given.is_empty() {
            if online_type || params.all("online").next().is_some() {
                whereabouts = Whereabouts::Online;
            }
            if let Some(place) = params.last("place").filter(|place| !place.is_empty()) {
                whereabouts = Whereabouts::AtPlace;
                location = place.to_owned();
            }
        }

        let zone = params.last("tz").unwrap_or_default();
        let zone = if !zone.is_empty() && TimeZone::get(zone).is_ok() {
            zone.to_owned()
        } else {
            DEFAULT_ZONE.to_owned()
        };

        let display = if params.all("map").next().is_some() {
            Display::Map
        } else {
            Display::Cards
        };

        EventSearch {
            phrase: params.last("phrase").unwrap_or_default().trim().to_owned(),
            whereabouts,
            only: Section::from_param(params.last("list").unwrap_or_default())
                .filter(|_| whereabouts != Whereabouts::Online && display == Display::Cards),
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
                params.last("from").unwrap_or_default(),
                params.last("to").unwrap_or_default(),
            ),
            zone,
            who: Who::from_param(params.last("who").unwrap_or_default()),
            types,
            topics: params.choices(ChoiceList::Topic, lists),
            tag: params.last("tag").unwrap_or_default().to_owned(),
            display,
            off_topic: Vec::new(),
        }
    }

    /// The search as the finder's address spells it, which reads back as
    /// the same search: what differs from the search the page opens with.
    pub fn params(&self) -> Vec<(&'static str, String)> {
        let mut params = Vec::new();
        if !self.phrase.is_empty() {
            params.push(("phrase", self.phrase.clone()));
        }
        if self.whereabouts != Whereabouts::default() {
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
        if let Some(section) = self.only {
            params.push(("list", section.param().to_owned()));
        }
        if self.when != When::Any {
            params.push(("when", self.when.param()));
            if let Some((from, to)) = self.when.chosen_days() {
                params.push(("from", from));
                params.push(("to", to));
            }
            if self.zone != DEFAULT_ZONE {
                params.push(("tz", self.zone.clone()));
            }
        }
        if self.who != Who::All {
            params.push(("who", self.who.param().to_owned()));
        }
        for list in TYPE_LISTS {
            params.extend(
                self.types
                    .iter()
                    .filter(|kind| kind.list == list)
                    .map(|kind| (choice_param(list), kind.slug.clone())),
            );
        }
        params.extend(
            self.topics
                .iter()
                .map(|slug| (choice_param(ChoiceList::Topic), slug.clone())),
        );
        if !self.tag.is_empty() {
            params.push(("tag", self.tag.clone()));
        }
        if self.display == Display::Map {
            params.push(("map", String::new()));
        }
        params
    }

    /// Where the search is, its results shown as `display` shows them. The
    /// map has no lists to choose from.
    pub fn shown_address(&self, display: Display) -> String {
        search_address(
            &EventSearch {
                display,
                only: None,
                ..self.clone()
            },
            1,
        )
    }

    /// Where the search is with nothing chosen but its words, how the
    /// results are shown, and the zone the visitor's days are in, as the
    /// Project Finder keeps its words.
    pub fn unfiltered_address(&self) -> String {
        search_address(
            &EventSearch {
                phrase: self.phrase.clone(),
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
                days: None,
            };
        };
        Span {
            from: self.start_of(first).map_or(now, |start| start.max(now)),
            days: self
                .start_of(last + 1.day())
                .map(|until| WantedDays { first, last, until }),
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

    /// Where the form says the results are from: where the search asked,
    /// except that near the visitor, when there was no telling where they
    /// are, is all locations, as the results are. Near a place not yet
    /// named stays so, for the place to be typed.
    pub fn whereabouts_shown(&self) -> Whereabouts {
        match self.whereabouts {
            Whereabouts::NearMe if self.place_unknown() => Whereabouts::AllLocations,
            whereabouts => whereabouts,
        }
    }

    /// The lists the search's cards are shown in. A search of only what's
    /// online has the one; one in person anywhere has every list but that.
    fn sections(&self) -> Vec<Section> {
        match (self.whereabouts, self.only) {
            (Whereabouts::Online, _) => vec![Section::Virtual],
            (Whereabouts::InPerson, Some(Section::Virtual) | None) => {
                vec![Section::Held, Section::Anywhere]
            }
            (_, Some(section)) => vec![section],
            (_, None) => Section::ALL.to_vec(),
        }
    }

    /// The list the map shows.
    fn mapped_section(&self) -> Section {
        match self.whereabouts {
            Whereabouts::Online => Section::Virtual,
            Whereabouts::NearMe
            | Whereabouts::AtPlace
            | Whereabouts::AllLocations
            | Whereabouts::InPerson => Section::Held,
        }
    }

    /// What a list is called.
    fn title(&self, section: Section) -> &'static str {
        match section {
            Section::Held => match self.area() {
                Some(Area::Near { .. }) => "Nearby events",
                Some(Area::State(_)) | None => "In-person events",
            },
            Section::Virtual => "Virtual events",
            Section::Anywhere => "Events you can do in person, wherever you are",
        }
    }

    /// What a list is called where there's little room, among the links to
    /// each of them.
    fn short_title(&self, section: Section) -> &'static str {
        match section {
            Section::Held => match self.area() {
                Some(Area::Near { .. }) => "Nearby",
                Some(Area::State(_)) | None => "In person",
            },
            Section::Anywhere => "In person, wherever you are",
            Section::Virtual => "Virtual",
        }
    }

    /// What the page is called: where it's looking.
    pub fn heading(&self) -> String {
        match self.whereabouts {
            Whereabouts::Online => "Virtual events".to_owned(),
            Whereabouts::InPerson => "In-person events in all locations".to_owned(),
            Whereabouts::NearMe | Whereabouts::AtPlace if !self.place_unknown() => {
                format!("Events {}", self.location.nearness())
            }
            Whereabouts::NearMe | Whereabouts::AtPlace | Whereabouts::AllLocations => {
                "Events in all locations".to_owned()
            }
        }
    }

    /// The same search in all locations. It's what's shown when nobody knows
    /// where the place searched near is.
    fn everywhere(&self) -> EventSearch {
        EventSearch {
            whereabouts: Whereabouts::AllLocations,
            location: Location::default(),
            ..self.clone()
        }
    }

    /// The same search of what's held in person in all locations.
    fn in_person_everywhere(&self) -> EventSearch {
        EventSearch {
            only: match self.display {
                Display::Cards => Some(Section::Held),
                Display::Map => None,
            },
            ..self.everywhere()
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

    /// Whether the search has a phrase to match: words, not all of which
    /// are left out ([`EventSearch::reading`]).
    fn has_terms(&self) -> bool {
        !self.reading().terms.is_empty()
    }

    /// The search without what it finds only through descriptions and
    /// `judge` judges isn't about its words ([`relevance`]), as the Project
    /// Finder's ([`FinderQuery::judged`]): of every event that's on from
    /// `from`, wherever it's held, since the finder shows the same search
    /// elsewhere when it finds nothing where it was asked. What can't be
    /// judged is kept.
    pub async fn judged(self, judge: &Judge, from: Timestamp) -> EventSearch {
        let off_topic = relevance::left_out(judge, &self.reading(), |qb| {
            qb.push(
                " FROM entities e JOIN events ev ON ev.event_id = e.target \
                 JOIN matched m ON m.id = e.target \
                 WHERE e.kind = 'Event' AND e.publish = 1 \
                 AND ev.event_id IN (SELECT event_id FROM event_instances WHERE \"end\" >= ",
            );
            qb.push_bind(TimeString::from(from));
            qb.push(")");
        })
        .await;
        EventSearch { off_topic, ..self }
    }

    /// What the phrase asks for, its words finished: the Event Finder's
    /// search is sent with a button ([`words::Typing`]).
    fn reading(&self) -> words::Reading {
        words::read(&self.phrase, words::Typing::Finished)
    }

    /// Everything before `SELECT …`: for a search with a phrase, how each
    /// event matches it, as the Project Finder's events do
    /// ([`push_matched_table`]).
    fn push_with(&self, qb: &mut QueryBuilder<Sqlite>) {
        let reading = self.reading();
        if !reading.terms.is_empty() {
            qb.push("WITH ");
            push_matched_table(qb, &reading, None);
            qb.push(" ");
        }
    }

    /// What `SELECT …` reads of how an event matched the phrase: its best
    /// tier, for a search with one.
    fn tier_column(&self) -> &'static str {
        match self.has_terms() {
            true => "m.tier",
            false => "NULL",
        }
    }

    /// Everything after `SELECT …`: the published events with a session in
    /// `span` that match, and are in `section`. What matches the phrase,
    /// for a search with one, is what reaches any tier, its best as `m`.
    fn push_from_where(&self, qb: &mut QueryBuilder<Sqlite>, section: Section, span: Span) {
        qb.push(" FROM entities e JOIN events ev ON ev.event_id = e.target");
        if self.has_terms() {
            qb.push(" JOIN matched m ON m.id = e.target");
        }
        qb.push(
            " WHERE e.kind = 'Event' AND e.publish = 1 \
             AND ev.event_id IN (SELECT event_id FROM event_instances WHERE \"end\" >= ",
        );
        qb.push_bind(TimeString::from(span.from));
        if let Some(days) = span.days {
            // An all-day session's days meet those wanted; else (with no
            // days, NULL) it begins before the last wanted ends.
            qb.push(" AND COALESCE(first_day <= ");
            qb.push_bind(days.last.to_string());
            qb.push(" AND last_day >= ");
            qb.push_bind(days.first.to_string());
            qb.push(", \"begin\" < ");
            qb.push_bind(TimeString::from(days.until));
            qb.push(")");
        }
        qb.push(")");

        if !self.tag.is_empty() {
            push_tag_condition(qb, "event_tags", "event_id", "ev.event_id", &self.tag);
        }

        self.push_section(qb, section);

        match self.who {
            Who::All => {}
            Who::Everyone => {
                qb.push(" AND NOT ev.specific_audience");
            }
            Who::Group => {
                qb.push(" AND ev.specific_audience");
            }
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

        push_picks_any(
            qb,
            "ev.event_id",
            ChoiceList::Topic,
            ValueKey::Slug,
            &self.topics,
        );

        push_not_off_topic(qb, "ev.event_id", &self.off_topic);
    }

    /// Narrow to the events in `section`. A search of only what's online
    /// holds nothing back for the list of what's held somewhere.
    fn push_section(&self, qb: &mut QueryBuilder<Sqlite>, section: Section) {
        qb.push(" AND ");
        match section {
            Section::Held => self.push_held(qb),
            Section::Virtual => {
                qb.push(OnlineEvents::Joinable.test());
                if self.whereabouts != Whereabouts::Online {
                    // Being near is NULL of an event with no place.
                    qb.push(" AND ");
                    self.push_held(qb);
                    qb.push(" IS NOT TRUE");
                }
            }
            Section::Anywhere => {
                qb.push(done_anywhere());
            }
        }
    }

    /// Push SQL true when an event is held in the search's area. A search
    /// with no area isn't narrowed to one: it's in all locations, or nobody
    /// knows what would be in it.
    fn push_held(&self, qb: &mut QueryBuilder<Sqlite>) {
        qb.push("(");
        qb.push(held_somewhere());
        if let Some(area) = self.area() {
            qb.push(" AND ");
            push_area(qb, area);
        }
        qb.push(")");
    }

    /// What has every word of the phrase first, for a search with one;
    /// then soonest first: by the first session to begin in `span`, then,
    /// for an event only under way by then, by when it ends.
    fn push_order(&self, qb: &mut QueryBuilder<Sqlite>, span: Span) {
        qb.push(" ORDER BY ");
        if self.has_terms() {
            qb.push("m.tier, ");
        }
        qb.push(
            "(SELECT MIN(i.\"begin\") FROM event_instances i \
             WHERE i.event_id = ev.event_id AND i.\"begin\" >= ",
        );
        qb.push_bind(TimeString::from(span.from));
        if let Some(days) = span.days {
            qb.push(" AND i.\"begin\" < ");
            qb.push_bind(TimeString::from(days.until));
        }
        qb.push(
            ") IS NULL, (SELECT MIN(i.\"begin\") FROM event_instances i \
             WHERE i.event_id = ev.event_id AND i.\"begin\" >= ",
        );
        qb.push_bind(TimeString::from(span.from));
        if let Some(days) = span.days {
            qb.push(" AND i.\"begin\" < ");
            qb.push_bind(TimeString::from(days.until));
        }
        qb.push(
            "), (SELECT MIN(i.\"end\") FROM event_instances i \
             WHERE i.event_id = ev.event_id AND i.\"end\" >= ",
        );
        qb.push_bind(TimeString::from(span.from));
        qb.push("), e.target");
    }

    /// How many events in `span` are in `section`, or, on the map, how many
    /// of them it shows; and the best tier any matched the phrase by, for a
    /// search with one that found something.
    async fn count_in(
        &self,
        pool: &SqlitePool,
        section: Section,
        span: Span,
    ) -> Result<(u32, Option<Tier>), Error> {
        let mut qb = QueryBuilder::new("");
        self.push_with(&mut qb);
        qb.push(format!("SELECT COUNT(*), MIN({})", self.tier_column()));
        self.push_from_where(&mut qb, section, span);
        if self.display == Display::Map {
            push_on_the_map(&mut qb);
        }
        let (count, best): (i64, Option<i64>) = qb.build_query_as().fetch_one(pool).await?;
        Ok((
            u32::try_from(count).unwrap_or(u32::MAX),
            best.and_then(Tier::of_number),
        ))
    }

    /// Page `page` of the events in `span` that are in `section`, at `size`
    /// events to a page.
    async fn page_in(
        &self,
        pool: &SqlitePool,
        section: Section,
        page: u32,
        size: u32,
        span: Span,
    ) -> Result<Vec<Hit>, Error> {
        let mut qb = QueryBuilder::new("");
        self.push_with(&mut qb);
        qb.push(format!(
            "SELECT e.target, e.slug, ev.name, {} AS tier",
            self.tier_column()
        ));
        self.push_from_where(&mut qb, section, span);
        self.push_order(&mut qb, span);
        qb.push(" LIMIT ");
        qb.push_bind(i64::from(size));
        qb.push(" OFFSET ");
        qb.push_bind(i64::from(page.max(1) - 1) * i64::from(size));

        Ok(qb
            .build()
            .fetch_all(pool)
            .await?
            .into_iter()
            .map(|row| Hit {
                kind: HitKind::Event,
                target: row.get("target"),
                slug: row.get("slug"),
                name: row.get("name"),
                tier: row.get::<Option<i64>, _>("tier").and_then(Tier::of_number),
            })
            .collect())
    }

    /// Every event found in `span` that's on the map, for the map to show.
    async fn mapped_in(&self, pool: &SqlitePool, span: Span) -> Result<Vec<MapEvent>, Error> {
        let mut qb = QueryBuilder::new("");
        self.push_with(&mut qb);
        qb.push("SELECT e.slug, ev.name, ST_X(ev.point) AS longitude, ST_Y(ev.point) AS latitude");
        self.push_from_where(&mut qb, self.mapped_section(), span);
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

/// Push SQL true when an event is in `area`.
fn push_area(qb: &mut QueryBuilder<Sqlite>, area: Area) {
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
            qb.push(") OR (ev.regions IS NOT NULL AND ST_Intersects(ev.regions, ");
            push_search_point(qb, latitude, longitude);
            qb.push(") = 1))");
        }
        Area::State(state) => push_in_regions(qb, &EVENTS, &[state.name]),
    }
}

/// Narrow to the events the map can show: those held at a point.
fn push_on_the_map(qb: &mut QueryBuilder<Sqlite>) {
    qb.push(" AND ev.point IS NOT NULL AND NOT (ST_X(ev.point) = 0 AND ST_Y(ev.point) = 0) AND ");
    qb.push(held_somewhere());
}

/// A list of the events found, each event as a `T`.
#[derive(Debug)]
struct Listing<T> {
    section: Section,
    title: &'static str,
    short_title: &'static str,
    total: u32,
    events: Vec<T>,

    /// Where the whole list is, when this is only the start of it.
    more: Option<String>,
}

impl<T> Listing<T> {
    /// What the link to the whole list says.
    fn see_all(&self) -> String {
        format!(
            "See all {} {}",
            thousands(i64::from(self.total)),
            uncapitalized(self.title)
        )
    }

    /// The list, showing its events as `events`.
    fn with_events<U>(self, events: Vec<U>) -> Listing<U> {
        Listing {
            section: self.section,
            title: self.title,
            short_title: self.short_title,
            total: self.total,
            events,
            more: self.more,
        }
    }
}

/// The search of what's held in person in all locations, offered when the
/// one made has none, and how many events it finds.
#[derive(Debug, Clone, PartialEq, Eq, TemplateOnce)]
#[template(path = "finder/in_person_everywhere.stpl.html")]
struct Offer {
    address: String,
    count: u32,
}

/// What a search shows, and what else is offered beside it. When nobody
/// knows where it's near, it's what [`EventSearch::everywhere`] finds.
#[derive(Debug)]
struct Found {
    /// How many events there are to show.
    total: u32,
    page: u32,

    /// The best tier any event shown matched the phrase by, for a search
    /// with one that found something.
    tier: Option<Tier>,

    /// Whether there's more than one list, each only the start of it.
    is_overview: bool,

    /// Whether there's nothing in the list of what's held where the search
    /// is.
    nothing_held: bool,

    /// The events as lists, or on the map.
    listings: Vec<Listing<Hit>>,
    mapped: Vec<MapEvent>,

    offer: Option<Offer>,
}

impl Found {
    /// What `search` shows on page `page`.
    async fn of(
        pool: &SqlitePool,
        search: &EventSearch,
        page: u32,
        span: Span,
    ) -> Result<Found, Error> {
        let shown = if search.place_unknown() {
            search.everywhere()
        } else {
            search.clone()
        };

        let sections = shown.sections();
        let is_overview = shown.display == Display::Cards && sections.len() > 1;
        let (page, size) = if is_overview {
            (1, PREVIEW_SIZE)
        } else {
            (page, PAGE_SIZE)
        };

        let mut listings = Vec::new();
        let mut mapped = Vec::new();
        let mut best = None;
        match shown.display {
            Display::Cards => {
                for section in sections {
                    let (total, tier) = shown.count_in(pool, section, span).await?;
                    best = best.into_iter().chain(tier).min();
                    listings.push(Listing {
                        section,
                        title: shown.title(section),
                        short_title: shown.short_title(section),
                        total,
                        events: shown.page_in(pool, section, page, size, span).await?,
                        more: (is_overview && total > size).then(|| {
                            search_address(
                                &EventSearch {
                                    only: Some(section),
                                    ..search.clone()
                                },
                                1,
                            )
                        }),
                    });
                }
            }
            Display::Map => {
                best = shown.count_in(pool, shown.mapped_section(), span).await?.1;
                mapped = shown.mapped_in(pool, span).await?;
            }
        }
        let total = match shown.display {
            Display::Cards => listings.iter().map(|listing| listing.total).sum(),
            Display::Map => u32::try_from(mapped.len()).unwrap_or(u32::MAX),
        };

        let nothing_held = listings
            .iter()
            .any(|listing| listing.section == Section::Held && listing.total == 0);
        let widens = match shown.whereabouts {
            Whereabouts::Online => true,
            Whereabouts::NearMe | Whereabouts::AtPlace => match shown.display {
                Display::Cards => nothing_held,
                Display::Map => mapped.is_empty(),
            },
            Whereabouts::AllLocations | Whereabouts::InPerson => false,
        };
        let offer = if widens {
            let in_person = search.in_person_everywhere();
            let (count, _) = in_person.count_in(pool, Section::Held, span).await?;
            (count > 0).then(|| Offer {
                address: search_address(&in_person, 1),
                count,
            })
        } else {
            None
        };

        // What's held there is what was asked for, so having none is said.
        listings.retain(|listing| listing.total > 0 || listing.section == Section::Held);

        Ok(Found {
            total,
            page,
            tier: best,
            is_overview,
            nothing_held,
            listings,
            mapped,
            offer,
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
    // The search's own address: what it found the events by, not every
    // field the form sent. Back on "Near me", say, the form still sends the
    // place it was at, which this search doesn't look at.
    let searched = search_address(&search, params.page());

    let now = Timestamp::now();
    let today = search.today(now);
    let span = search.span(now);
    let judge = Judge::of(req, user_info.as_ref().map(|user| user.user_id), client_ip);
    let search = search.judged(&judge, span.from).await;
    let mut found = Found::of(db(), &search, params.page(), span)
        .await
        .map_err(internal)?;
    let mut listings = Vec::new();
    for listing in std::mem::take(&mut found.listings) {
        let cards = cards(&listing.events).await.map_err(internal)?;
        listings.push(listing.with_events(cards));
    }

    if super::view::is_logged_search(req) {
        let logged = FinderQuery {
            phrase: search.phrase.clone(),
            location: search.location.name.clone(),
            longitude: search.location.longitude(),
            latitude: search.location.latitude(),
            tag: search.tag.clone(),
            topic: search.topics.clone(),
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
            total: if search.place_unknown() {
                0
            } else {
                found.total
            },
            tier: found.tier,
            typed: None,
            fell_back: false,
            location_type: Some(search.whereabouts.param().to_owned()),
            event_start: days.map(|(first, _)| first.to_string()),
            event_end: days.map(|(_, last)| last.to_string()),
            show_past: false,
        }
        .send();
    }

    let content = page_content(search, lists, found, listings, now).map_err(internal)?;
    let head = PageHead {
        title: "Event Finder".to_owned(),
        description: "Find upcoming citizen science events, online and near you.".to_owned(),
        image: String::new(),
        canonical: format!("https://{}{PATH}", env!("DOMAIN")),
        markdown: None,
        structured_data: None,
        indexable: true,
    };

    let mut response = page_response(
        content,
        Head::default().with_geosearch(),
        head,
        PATH.to_owned(),
        user_info,
    )
    .await
    .map_err(internal)?;
    // A search swapped into the page shows its own address in the address
    // bar, where htmx would otherwise push the form's.
    if swapping(req.headers())
        && let Ok(searched) = poem::http::HeaderValue::from_str(&searched)
    {
        response.headers_mut().insert("HX-Push-Url", searched);
    }
    Ok(response)
}

/// Whether a request is htmx swapping a response into the page, not
/// restoring a page from history, which wants the whole page.
pub(super) fn swapping(headers: &poem::http::HeaderMap) -> bool {
    headers.contains_key("HX-Request") && !headers.contains_key("HX-History-Restore-Request")
}

fn internal(e: impl std::fmt::Display) -> poem::Error {
    poem::Error::from_string(e.to_string(), StatusCode::INTERNAL_SERVER_ERROR)
}

/// The page for `search`, showing what was found, its lists' cards made.
fn page_content(
    search: EventSearch,
    lists: ChoiceLists,
    found: Found,
    listings: Vec<Listing<Card>>,
    now: Timestamp,
) -> Result<EventFinder, Error> {
    let span = search.span(now);
    Ok(EventFinder {
        chips: chips(&search, &lists),
        heading: search.heading(),
        pager: (search.display == Display::Cards && !found.is_overview)
            .then(|| {
                Pager::new(found.page, found.total, PAGE_SIZE, |number| {
                    search_address(&search, number)
                })
            })
            .flatten(),
        type_groups: type_groups(&lists, &search),
        mapped: serde_json::to_string(&found.mapped)?.replace("</", "<\\/"),
        change_location: ChangeLocation {
            address: search_address(&search.elsewhere(), 1),
            guessed: search.whereabouts == Whereabouts::NearMe && !search.place_unknown(),
        },
        search,
        is_overview: found.is_overview,
        nothing_held: found.nothing_held,
        offer: found.offer,
        page: found.page,
        total: found.total,
        listings,
        from: span.from,
        geosearch_key: env!("GEOSEARCH_KEY"),
        lists,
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
        Whereabouts::NearMe
        | Whereabouts::AllLocations
        | Whereabouts::Online
        | Whereabouts::InPerson => Location::default(),
    }
}

/// The event types the form offers, under each list's heading, as the event
/// form and page name it ([`ChoiceList::heading`]): every value that isn't
/// retired. A retired one the search asked for is kept unoffered
/// ([`EventFinder::kept_picks`]), as orrery keeps it. Only the lists that
/// offer any.
fn type_groups(lists: &ChoiceLists, search: &EventSearch) -> Vec<TypeGroup> {
    OFFERED_TYPE_LISTS
        .into_iter()
        .map(|list| TypeGroup {
            list,
            legend: list.heading(),
            name: choice_param(list),
            offered: lists
                .get(list)
                .iter()
                .filter(|value| value.deprecated.is_none())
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
    pub list: ChoiceList,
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

/// A chip for each filter `search` found the events with, in orrery's
/// order: the place, the days, the types, the topics, who may come, and
/// the tag.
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
        Whereabouts::InPerson => Some("In person anywhere".to_owned()),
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
        add(value.name.clone(), without);
    }

    for slug in &search.topics {
        let named = lists
            .get(ChoiceList::Topic)
            .iter()
            .find(|value| value.slug == *slug);
        if let Some(value) = named {
            let mut without = search.clone();
            without.topics.retain(|topic| topic != slug);
            add(value.name.clone(), without);
        }
    }

    if search.who != Who::All {
        add(
            search.who.label().to_owned(),
            EventSearch {
                who: Who::All,
                ..search.clone()
            },
        );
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

/// `phrase`, to go on with.
fn uncapitalized(phrase: &str) -> String {
    let mut letters = phrase.chars();
    match letters.next() {
        Some(first) => first.to_lowercase().chain(letters).collect(),
        None => String::new(),
    }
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
    /// The search made. When nobody knows where it's near, the events are
    /// what [`EventSearch::everywhere`] finds instead.
    search: EventSearch,

    /// What the page is called.
    heading: String,

    /// Whether there's more than one list, each only the start of it.
    is_overview: bool,

    /// Whether there's nothing held where the search is.
    nothing_held: bool,

    offer: Option<Offer>,
    change_location: ChangeLocation,

    page: u32,
    total: u32,
    listings: Vec<Listing<Card>>,
    chips: Vec<Chip>,
    pager: Option<Pager>,

    /// The event types offered, under the question each list answers.
    type_groups: Vec<TypeGroup>,

    /// The lists the topics are offered from.
    lists: ChoiceLists,

    /// The events on the map, as JSON for its script.
    mapped: String,

    /// From when the events were searched.
    from: Timestamp,

    geosearch_key: &'static str,
}

impl EventFinder {
    /// The picks the form doesn't offer, each as its parameter and value:
    /// any topic not in its list, and the types it doesn't offer, retired
    /// ones and those of the lists it doesn't offer.
    fn kept_picks(&self) -> Vec<(&'static str, &String)> {
        let mut kept: Vec<_> = self.topic_checks().unoffered().collect();
        kept.extend(
            self.search
                .types
                .iter()
                .filter(|kind| !self.offers_type(kind))
                .map(|kind| (choice_param(kind.list), &kind.slug)),
        );
        kept
    }

    /// Whether the form offers the event type `kind` as a checkbox.
    fn offers_type(&self, kind: &EventType) -> bool {
        self.type_groups.iter().any(|group| {
            group.list == kind.list && group.offered.iter().any(|(slug, _)| *slug == kind.slug)
        })
    }

    /// The topics the form's More filters foldout offers.
    fn topic_checks(&self) -> ChoiceChecks<'_> {
        ChoiceChecks::of(
            ChoiceList::Topic,
            "Topics",
            &self.lists,
            &self.search.topics,
        )
    }

    /// How many of the choices the form's More filters foldout offers the
    /// search made, each a box it shows ticked: the types and topics it
    /// offers, and only events open to everyone. Those it keeps without
    /// offering (`kept_picks`, and `who=group`) are chips, not counted.
    fn more_chosen(&self) -> usize {
        let types = self
            .search
            .types
            .iter()
            .filter(|kind| self.offers_type(kind))
            .count();
        let topics = self.search.topics.len() - self.topic_checks().unoffered().count();
        types + topics + usize::from(self.search.who == Who::Everyone)
    }

    /// Each list with its cards, which are told apart by their place on the
    /// page.
    fn listed_cards(&self) -> impl Iterator<Item = (&Listing<Card>, Vec<FinderCard<'_>>)> {
        let mut shown = 0;
        self.listings.iter().map(move |listing| {
            let first = shown;
            shown += listing.events.len();
            let cards = listing
                .events
                .iter()
                .zip(first..)
                .map(|(card, index)| FinderCard {
                    card,
                    index,
                    in_event_finder: true,
                    from: self.from,
                })
                .collect();
            (listing, cards)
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
