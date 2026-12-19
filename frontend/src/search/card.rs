//! What a finder result's card shows: one load of every result on a page,
//! as orrery's `src/finder/card.rs` loads them. Where a project or event is
//! held is read as its own page reads it ([`StoredLocation`],
//! [`StoredPlace`]), so a card and the page it links to always agree.
//!
//! The home page's list of what's near the visitor and the concierge show
//! the same cards, with a line of each description ([`Card::summary`]) and,
//! loaded from a point ([`cards_near`]), how far away each is.

use std::collections::HashMap;

use anyhow::Error;
use common::{message::location::Point, shared::db, timestring::TimeString};
use futures::future::join_all;
use jiff::{Timestamp, tz::TimeZone};
use sailfish::TemplateOnce;
use sqlx::{QueryBuilder, Row, Sqlite, SqlitePool};

use super::{
    description_excerpt,
    query::{Hit, HitKind, Located, Tier, measurable_footprint, push_search_point},
};
use crate::{
    audience::{AgeBands, Audience},
    event::{
        CardDate, EventInstance,
        detail::{Attendance, Place, StoredPlace},
        session::Session,
        zone::EventVenue,
    },
    local_time::Clocks,
    project::{
        detail::NO_IMAGE,
        location::{StoredLocation, Where},
    },
    rewrite::Described,
    thumbnail::thumbnail_url,
};

/// The size of the box a card's picture is fitted into: twice the widest a
/// card's picture is shown, at its 3:2.
const PICTURE_WIDTH: u32 = 720;
const PICTURE_HEIGHT: u32 = 480;

/// How long a card's line of its description runs, in characters.
const SUMMARY_LENGTH: usize = 200;

/// Miles to the kilometre.
const MILES_PER_KM: f64 = 0.621371;

/// One result.
#[derive(Debug, Clone)]
pub struct Card {
    pub name: String,
    pub slug: String,

    /// Its own picture, sized for a card; None when it has none.
    pub picture: Option<String>,

    pub image_credit: String,

    /// The beginning of its description, as plain text.
    pub summary: String,

    /// How far it is from the point it was loaded near, in kilometres: to
    /// its point, or the nearest edge of its area (none from inside it).
    /// None when it wasn't loaded near one, or it's nowhere to measure.
    pub distance_km: Option<f64>,

    /// The best tier it matched the search's phrase by, as its result says
    /// ([`Hit::tier`]): None when it wasn't found by a phrase.
    pub tier: Option<Tier>,

    pub kind: CardKind,
}

/// What a card holds that only a project's or only an event's does.
#[derive(Debug, Clone)]
pub enum CardKind {
    Project(ProjectCard),
    Event(Box<EventCard>),
}

/// What a project's card holds.
#[derive(Debug, Clone)]
pub struct ProjectCard {
    pub is_affiliate: bool,
    pub goal: String,
    pub task: String,
    pub place: Where,

    /// Its area as GeoJSON, when its place has a map to draw.
    pub coverage: Option<String>,
}

/// What an event's card holds.
#[derive(Debug, Clone)]
pub struct EventCard {
    /// Who it's for, as a card says it ([`Audience::line`]).
    pub who: String,

    /// The zone of its venue, whose clocks its times are told on; None
    /// tells them on the reader's.
    pub zone: Option<TimeZone>,

    pub place: Place,

    /// Its sessions, earliest first.
    pub sessions: Vec<Session>,
}

impl EventCard {
    /// The session a listing searched from `from` is about: the first that
    /// hasn't ended by then, else the last it held. None for an event that
    /// never gave its dates.
    pub fn session_from(&self, from: Timestamp) -> Option<&Session> {
        crate::event::session::session_from(&self.sessions, from)
    }
    /// The event's clocks, its venue's, or the viewer's when it has none, as
    /// its page tells its dates on.
    pub fn clocks(&self) -> Clocks<'_> {
        Clocks::of(self.zone.as_ref())
    }

    /// The banner over the card's picture naming the day `session` begins,
    /// which `told` says whether the card also tells.
    pub fn banner(&self, session: &Session, told: CardDate) -> String {
        crate::event::date_banner(Some(session), self.zone.as_ref(), told)
    }
}

/// One result's card, on either finder. A project's shows its goal, task
/// and where; an event's its session from `from` on, where, and, in the
/// Event Finder, who may come. Only the Project Finder's event cards carry
/// the date banner, as orrery's do.
/// `index` tells the cards on a page apart.
#[derive(TemplateOnce)]
#[template(path = "finder/card.stpl.html")]
pub struct FinderCard<'a> {
    pub card: &'a Card,
    pub index: usize,
    pub in_event_finder: bool,
    pub from: Timestamp,
}

impl Card {
    /// The event's part of the card, for a card of an event.
    pub fn event(&self) -> Option<&EventCard> {
        match &self.kind {
            CardKind::Event(event) => Some(event),
            CardKind::Project(_) => None,
        }
    }

    /// How people attend it, which an event's card says first.
    pub fn attendance(&self) -> Option<Attendance> {
        self.event().and_then(|event| Attendance::of(&event.place))
    }

    pub fn is_affiliate(&self) -> bool {
        matches!(&self.kind, CardKind::Project(project) if project.is_affiliate)
    }

    /// The picture to show: its own, else the site's stand-in for none.
    pub fn shown_picture(&self) -> &str {
        self.picture.as_deref().unwrap_or(NO_IMAGE)
    }

    /// The image credit, when there is one to show: some are the word
    /// "null", left by an old import.
    pub fn credit(&self) -> &str {
        match self.image_credit.trim() {
            "null" => "",
            credit => credit,
        }
    }

    /// Its area as GeoJSON, when it has one with a map to draw.
    pub fn coverage(&self) -> Option<&str> {
        match &self.kind {
            CardKind::Project(project) => project.coverage.as_deref(),
            CardKind::Event(event) => event.place.coverage(),
        }
    }

    /// Where it's held, on one line.
    pub fn place_label(&self) -> String {
        match &self.kind {
            CardKind::Project(project) => project.place.label().to_owned(),
            CardKind::Event(event) => event.place.line(),
        }
    }

    /// How far it is from the point it was loaded near, in miles.
    pub fn distance_mi(&self) -> Option<f64> {
        self.distance_km.map(|km| km * MILES_PER_KM)
    }

    /// The address of its page.
    pub fn link(&self) -> String {
        match &self.kind {
            CardKind::Project(_) => crate::project::detail::path(&self.slug),
            CardKind::Event(_) => crate::event::detail::path(&self.slug),
        }
    }
}

/// The cards for these results, in the same order, each with the tier its
/// result matched by. A result whose row has vanished since the search is
/// left out.
pub async fn cards(hits: &[Hit]) -> Result<Vec<Card>, Error> {
    let ids_of = |kind: HitKind| -> Result<String, Error> {
        Ok(serde_json::to_string(
            &hits
                .iter()
                .filter(|hit| hit.kind == kind)
                .map(|hit| hit.target.as_str())
                .collect::<Vec<_>>(),
        )?)
    };

    let (mut projects, mut events) = tokio::try_join!(
        project_cards(ids_of(HitKind::Project)?),
        event_cards(ids_of(HitKind::Event)?),
    )?;

    Ok(hits
        .iter()
        .filter_map(|hit| {
            let mut card = match hit.kind {
                HitKind::Project => projects.remove(&hit.target),
                HitKind::Event => events.remove(&hit.target),
            }?;
            card.tier = hit.tier;
            Some(card)
        })
        .collect())
}

/// The cards for these results, in the same order, each with how far it is
/// from `point`.
pub async fn cards_near(hits: &[Hit], point: Point) -> Result<Vec<Card>, Error> {
    let (mut cards, distances) = tokio::try_join!(cards(hits), distances(hits, point))?;
    for card in &mut cards {
        card.distance_km = distances.get(&card.slug).copied();
    }
    Ok(cards)
}

/// How far each of these results is from `point`, in kilometres, by slug:
/// to its point, or the nearest edge of an area that can be measured, the
/// way the finder measures nearness ([`measurable_footprint`]). What has
/// neither is left out.
async fn distances(hits: &[Hit], point: Point) -> Result<HashMap<String, f64>, Error> {
    distances_in(db(), hits, point).await
}

async fn distances_in(
    pool: &SqlitePool,
    hits: &[Hit],
    point: Point,
) -> Result<HashMap<String, f64>, Error> {
    let mut distances = HashMap::new();
    for (kind, located, table, id) in [
        (
            HitKind::Project,
            Located::Project,
            "projects p",
            "p.project_id",
        ),
        (HitKind::Event, Located::Event, "events ev", "ev.event_id"),
    ] {
        let slugs: Vec<&str> = hits
            .iter()
            .filter(|hit| hit.kind == kind)
            .map(|hit| hit.slug.as_str())
            .collect();
        if slugs.is_empty() {
            continue;
        }
        let alias = located.alias();

        let mut qb: QueryBuilder<Sqlite> = QueryBuilder::new(format!(
            "SELECT e.slug, CASE \
             WHEN {alias}.point IS NOT NULL \
               AND NOT (ST_X({alias}.point) = 0 AND ST_Y({alias}.point) = 0) \
             THEN ST_Distance({alias}.point, "
        ));
        push_search_point(&mut qb, point.latitude, point.longitude);
        qb.push(format!(
            ", 1) / 1000.0 WHEN {} THEN ST_Distance({alias}.regions, ",
            measurable_footprint(located)
        ));
        push_search_point(&mut qb, point.latitude, point.longitude);
        qb.push(format!(
            ", 1) / 1000.0 END AS km FROM entities e JOIN {table} ON {id} = e.target \
             WHERE e.slug IN (SELECT value FROM json_each("
        ));
        qb.push_bind(serde_json::to_string(&slugs)?);
        qb.push("))");

        for row in qb.build().fetch_all(pool).await? {
            if let Some(km) = row.get::<Option<f64>, _>("km") {
                distances.insert(row.get("slug"), km);
            }
        }
    }
    Ok(distances)
}

/// A picture sized for a card, or None for none.
async fn card_picture(image: &str) -> Option<String> {
    let image = image.trim();
    if image.is_empty() {
        return None;
    }
    Some(thumbnail_url(image, PICTURE_WIDTH, PICTURE_HEIGHT).await)
}

/// The cards of the projects `ids`, a JSON array, by project id.
async fn project_cards(ids: String) -> Result<HashMap<String, Card>, Error> {
    let rows = sqlx::query!(
        r#"SELECT p.project_id AS "project_id!", p.name, e.slug,
                  p.image, p.image_credit, p.description,
                  p.is_affiliate AS "is_affiliate: bool",
                  p.goal, p.task, p.location_type, p.location_landuse,
                  p.regions_description, p.location_description,
                  p.address, p.city, p.state, p.country,
                  (SELECT geojson FROM coverage_display WHERE target = p.project_id)
                      AS "regions: Option<String>"
           FROM projects p
           JOIN entities e ON e.kind = 'Project' AND e.target = p.project_id
           WHERE p.project_id IN (SELECT value FROM json_each(?))"#,
        ids
    )
    .fetch_all(db())
    .await?;

    let pictures = join_all(rows.iter().map(|row| card_picture(&row.image))).await;

    Ok(rows
        .into_iter()
        .zip(pictures)
        .map(|(row, picture)| {
            let (place, coverage) = StoredLocation {
                location_type: &row.location_type,
                landuse: &row.location_landuse,
                regions_description: &row.regions_description,
                location_description: &row.location_description,
                city: &row.city,
                state: &row.state,
                country: &row.country,
                address: &row.address,
                regions: row.regions.as_ref().and_then(Option::as_deref),
            }
            .read();

            (
                row.project_id,
                Card {
                    name: row.name,
                    slug: row.slug,
                    picture,
                    image_credit: row.image_credit,
                    summary: description_excerpt(&row.description, SUMMARY_LENGTH),
                    distance_km: None,
                    tier: None,
                    kind: CardKind::Project(ProjectCard {
                        is_affiliate: row.is_affiliate,
                        goal: row.goal,
                        task: row.task,
                        place,
                        coverage,
                    }),
                },
            )
        })
        .collect())
}

/// The cards of the events `ids`, a JSON array, by event id.
async fn event_cards(ids: String) -> Result<HashMap<String, Card>, Error> {
    let rows = sqlx::query!(
        r#"SELECT ev.event_id AS "event_id!", ev.name, e.slug,
                  ev.image, ev.image_credit, ev.description, ev.limited_to,
                  ev.specific_audience AS "specific_audience: bool",
                  ev.location_type, ev.entirely_online AS "entirely_online: bool",
                  ev.also_online AS "also_online: bool",
                  ev.location_name, ev.location_description,
                  ev.address, ev.city, ev.state, ev.zip, ev.country,
                  ST_Y(ev.point) AS "latitude: f64",
                  ST_X(ev.point) AS "longitude: f64",
                  (SELECT geojson FROM coverage_display WHERE target = ev.event_id)
                      AS "regions: Option<String>"
           FROM events ev
           JOIN entities e ON e.kind = 'Event' AND e.target = ev.event_id
           WHERE ev.event_id IN (SELECT value FROM json_each(?))"#,
        ids
    )
    .fetch_all(db())
    .await?;

    let session_rows = sqlx::query!(
        r#"SELECT event_id, "begin", "end" FROM event_instances
           WHERE event_id IN (SELECT value FROM json_each(?))
           ORDER BY "begin""#,
        ids
    )
    .fetch_all(db())
    .await?;

    let mut sessions: HashMap<String, Vec<Session>> = HashMap::new();
    for row in session_rows {
        let instance = EventInstance {
            begin: TimeString::try_from(row.begin)?,
            end: TimeString::try_from(row.end)?,
        };
        if let Some(session) = Session::of(&instance) {
            sessions.entry(row.event_id).or_default().push(session);
        }
    }

    let bands = AgeBands::load().await?;
    let mut audiences = Audience::read_each(
        rows.iter()
            .map(|row| {
                (
                    row.event_id.clone(),
                    row.specific_audience,
                    row.limited_to.clone(),
                )
            })
            .collect(),
    )
    .await?;

    let pictures = join_all(rows.iter().map(|row| card_picture(&row.image))).await;

    Ok(rows
        .into_iter()
        .zip(pictures)
        .map(|(row, picture)| {
            let zone = EventVenue {
                latitude: row.latitude,
                longitude: row.longitude,
                location_type: &row.location_type,
                entirely_online: row.entirely_online,
            }
            .zone();

            let place = Place::stored(StoredPlace {
                location_type: &row.location_type,
                entirely_online: row.entirely_online,
                also_online: row.also_online,
                name: &row.location_name,
                location_description: &row.location_description,
                street: &row.address,
                city: &row.city,
                state: &row.state,
                zip: &row.zip,
                country: &row.country,
                latitude: row.latitude,
                longitude: row.longitude,
                coverage: row.regions.flatten(),
                stands_for: Vec::new(),
            });

            let event_sessions = sessions.remove(&row.event_id).unwrap_or_default();
            let who = audiences
                .remove(&row.event_id)
                .unwrap_or_default()
                .shown(Described::Event)
                .line(&bands);
            (
                row.event_id,
                Card {
                    name: row.name,
                    slug: row.slug,
                    picture,
                    image_credit: row.image_credit,
                    summary: description_excerpt(&row.description, SUMMARY_LENGTH),
                    distance_km: None,
                    tier: None,
                    kind: CardKind::Event(Box::new(EventCard {
                        who,
                        zone,
                        place,
                        sessions: event_sessions,
                    })),
                },
            )
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use assert2::check;

    use super::*;
    use crate::{
        search::fixtures::{add_event, add_project, point, square},
        test_db::database,
    };

    fn hit(kind: HitKind, slug: &str) -> Hit {
        Hit {
            kind,
            target: slug.into(),
            slug: slug.into(),
            name: slug.into(),
            tier: None,
        }
    }

    fn event_card(who: &str) -> Card {
        Card {
            name: "Bioblitz".into(),
            slug: "bioblitz".into(),
            picture: None,
            image_credit: String::new(),
            summary: String::new(),
            distance_km: None,
            tier: None,
            kind: CardKind::Event(Box::new(EventCard {
                who: who.into(),
                zone: None,
                place: crate::event::detail::Place::Unstated,
                sessions: Vec::new(),
            })),
        }
    }

    /// Every event card says who may come, in either finder.
    #[test]
    fn an_event_card_says_who_may_come() {
        let shown = |card: &Card, in_event_finder| {
            FinderCard {
                card,
                index: 0,
                in_event_finder,
                from: Timestamp::now(),
            }
            .render_once()
            .unwrap()
        };
        for in_event_finder in [true, false] {
            check!(
                shown(&event_card("Open to everyone"), in_event_finder)
                    .contains(r#"<span class="finder-card__who">Open to everyone</span>"#)
            );
            let limited = shown(&event_card("Girl Scouts · Ages 6–12"), in_event_finder);
            check!(
                limited
                    .contains(r#"<span class="finder-card__who">Girl Scouts · Ages 6–12</span>"#)
            );
            check!(!limited.contains("Who can participate"));
        }
    }

    /// An event's card says first how people attend it; a card with nothing
    /// to say has the row all the same, empty, so its parts line up.
    #[test]
    fn an_event_card_says_first_how_people_attend() {
        let shown = |card: &Card| {
            FinderCard {
                card,
                index: 0,
                in_event_finder: true,
                from: Timestamp::now(),
            }
            .render_once()
            .unwrap()
        };
        let mut card = event_card("Open to everyone");
        if let CardKind::Event(event) = &mut card.kind {
            event.place = Place::Virtual;
        }
        let html = shown(&card);
        check!(html.contains("<span>Virtual</span></p>"));
        check!(
            html.find("finder-card__attendance") < html.find("finder-card__media"),
            "first"
        );

        let unstated = shown(&event_card("Open to everyone"));
        check!(unstated.contains(r#"<p class="finder-card__attendance"></p>"#));
    }

    #[tokio::test]
    async fn a_distance_is_to_the_point_or_the_nearest_edge_of_the_area() {
        let pool = database(None).await;
        let here = Point {
            latitude: 40.0,
            longitude: -75.0,
        };
        add_project(&pool, "north", "North", &point(41.0, -75.0)).await;
        add_project(&pool, "around", "Around", &square(40.0, -75.0, 1.0)).await;
        add_project(&pool, "online", "Online", "entirely_online = 1").await;
        add_event(&pool, "event", "Event", 1, &point(40.0, -74.0)).await;

        let hits = [
            hit(HitKind::Project, "north"),
            hit(HitKind::Project, "around"),
            hit(HitKind::Project, "online"),
            hit(HitKind::Event, "event"),
        ];
        let distances = distances_in(&pool, &hits, here).await.unwrap();

        // A degree of latitude is about 111 km; of longitude at 40°, 85 km.
        check!((distances["north"] - 111.0).abs() < 1.0);
        check!(distances["around"] == 0.0);
        check!(!distances.contains_key("online"));
        check!((distances["event"] - 85.0).abs() < 1.0);
    }
}
