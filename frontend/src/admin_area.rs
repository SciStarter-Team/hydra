//! Natural Earth's countries and states (or provinces, whatever a country's
//! first-level division is called there), and the ones an event held in an
//! area stands for, as orrery's `AdminArea` and core 0325 name them.
//!
//! Search engines ask an `Event` for a `location.address`, and where there's
//! no one place, for "the most representative location". An event held in
//! an area whose organizer typed no address is given the states or countries
//! its area stands for ([`StandsFor`]), by orrery's rule ([`representative`]):
//!
//! - the smallest state or country covering nearly all (95%) of the area's
//!   land, so a coastal area's sea doesn't count against it;
//! - failing that, each country holding a tenth or more of its land, when
//!   together they hold most of it: a box drawn around the United States
//!   takes in bits of Canada and Mexico, and is still the United States
//!   alone; an area split between the two is in both. Each stands for its
//!   part if that's at least half of the country, and otherwise its states
//!   do, by the same test: an area across the Pacific Northwest is in
//!   Washington, Oregon, Idaho, Montana, British Columbia and Alberta;
//! - failing that, the five countries holding the most of it: an area drawn
//!   around the path of an eclipse, from Morocco to Iran, is held in
//!   Algeria, Saudi Arabia, Sudan, Iran and Libya, though none holds a
//!   tenth of it;
//! - for an area that touches no land, a bay or a stretch of coast drawn
//!   just offshore, the nearest country within 25 km, and of its states the
//!   nearest within 25 km, if the data has any there;
//! - none for an area further out to sea.
//!
//! Each comes with its share of the area's land, which orders them, the
//! largest first.
//!
//! The shapes are compiled in (`data/admin_areas.geojson.gz`, Natural Earth
//! 5.1.1, public domain, simplified to about a kilometre, which is plenty to
//! tell which state an area lies in and nothing finer: orrery's very file).
//! Each frontend loads them into its own database when what it holds was
//! built from other data or under another rule ([`keep`]), and works out
//! again what every event stands for. An event's own answer is worked out
//! with its regions whenever its footprint is written
//! ([`crate::region::refresh_event`]).

use std::io::Read;

use anyhow::Error;
use common::{shared::db, transaction::Immediate};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use sqlx::SqliteExecutor;

/// The countries and states, as orrery's `orrery/core/data` holds them.
const DATA: &[u8] = include_bytes!("../data/admin_areas.geojson.gz");

/// What [`representative`] decides by, for [`built_under`]: a change to
/// the rule's thresholds, or to how areas are stored (lightened, migration
/// 20261218174418), changes this, so that every event's answer is worked
/// out again.
const RULE: &str = "one covering 95% of land, else countries of 10% holding over 50%, each \
     narrowed to its states unless it is half in, else the top 5; by share; off land, the nearest \
     state or country within 25 km; areas stored lightened";

/// Where the data and rule the areas were last loaded and the events last
/// matched under are recorded.
const BUILT_UNDER: &str = "admin-areas-built-under";

/// Whether what an area stands for is a country or a state (or province).
#[derive(Debug, Clone, Copy, PartialEq, Eq, sqlx::Type, Deserialize)]
#[sqlx(rename_all = "lowercase")]
#[serde(rename_all = "lowercase")]
pub enum AreaKind {
    Country,
    State,
}

/// A state or country an event's area stands for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StandsFor {
    pub kind: AreaKind,
    pub name: String,

    /// The country it is or lies in, and its ISO 3166-1 alpha-2 code; the
    /// code is empty for a few disputed or special areas.
    pub country: String,
    pub country_code: String,
}

impl StandsFor {
    /// What the area of the event `event_id` stands for, the largest share
    /// of its land first.
    pub async fn of_event(event_id: &str) -> Result<Vec<StandsFor>, Error> {
        Ok(sqlx::query_as!(
            StandsFor,
            r#"
            select a."kind" as "kind: AreaKind", a."name", a."country", a."country_code"
            from event_admin_areas ea
            join admin_areas a on a."admin_area_id" = ea."admin_area_id"
            where ea."event_id" = ?
            order by ea."share" desc, a."admin_area_id"
            "#,
            event_id
        )
        .fetch_all(db())
        .await?)
    }
}

/// What the areas held were loaded from and the events matched under: the
/// data's digest, and the rule.
fn built_under() -> String {
    let digest = Sha256::digest(DATA);
    let hex: String = digest.iter().map(|byte| format!("{byte:02x}")).collect();
    format!("{hex}; {RULE}")
}

/// Load the countries and states, and work out again what every event
/// stands for, unless what's held was built from this data under this rule.
/// Run once at startup.
pub async fn keep() {
    let built_under = built_under();
    match common::misc::get::<String>(BUILT_UNDER).await {
        Ok(Some(held)) if held == built_under => return,
        Ok(_) => {}
        Err(e) => {
            tracing::error!("Could not read what the admin areas were built under: {e}");
            return;
        }
    }

    let loaded = match load().await {
        Ok(loaded) => loaded,
        Err(e) => {
            tracing::error!("Could not load the admin areas: {e}");
            return;
        }
    };
    let matched = match rebuild_all().await {
        Ok(matched) => matched,
        Err(e) => {
            tracing::error!("Could not match events to the admin areas: {e}");
            return;
        }
    };
    tracing::info!("Loaded {loaded} admin areas; matched {matched} events held in areas");

    if let Err(e) = common::misc::set(BUILT_UNDER, built_under).await {
        tracing::error!("Could not record what the admin areas were built under: {e}");
    }
}

/// One of the data's features.
#[derive(Deserialize)]
struct Feature {
    properties: Properties,
    geometry: serde_json::Value,
}

#[derive(Deserialize)]
struct Properties {
    kind: AreaKind,
    name: String,
    country: String,
    country_code: String,
}

#[derive(Deserialize)]
struct Collection {
    features: Vec<Feature>,
}

/// The countries and states the data holds.
fn features() -> Result<Vec<Feature>, Error> {
    let mut json = String::new();
    flate2::read::GzDecoder::new(DATA).read_to_string(&mut json)?;
    Ok(serde_json::from_str::<Collection>(&json)?.features)
}

/// Replace the areas held with the data's, and report how many there are.
///
/// Each shape is stored valid, by the repair every polygon here gets
/// (migration 20261209183336): a few of Natural Earth's simplified shapes
/// cross themselves.
async fn load() -> Result<usize, Error> {
    let features = tokio::task::spawn_blocking(features).await??;

    let mut tx = Immediate::begin_with_retry(db(), None, None).await?;
    sqlx::query!("delete from event_admin_areas")
        .execute(&mut tx)
        .await?;
    sqlx::query!("delete from admin_areas")
        .execute(&mut tx)
        .await?;

    for feature in &features {
        insert(&mut tx, feature).await?;
    }

    tx.commit().await?;
    Ok(features.len())
}

/// Store `feature`, valid, with its size on the ground and its box.
async fn insert<'c>(executor: impl SqliteExecutor<'c>, feature: &Feature) -> Result<(), Error> {
    let geometry = feature.geometry.to_string();
    let Properties {
        kind,
        name,
        country,
        country_code,
    } = &feature.properties;
    sqlx::query!(
        r#"
            with given as (
              select CastToMultiPolygon(SetSRID(GeomFromGeoJSON(?1), 4326)) as "shape"
            ),
            valid as (
              select case when ST_IsValid("shape") is 1 then "shape"
                          else ST_Multi(ST_CollectionExtract(ST_MakeValid("shape"), 3)) end
                     as "shape"
              from given
            )
            insert into admin_areas
              ("kind", "name", "country", "country_code", "square_km",
               "min_x", "min_y", "max_x", "max_y", "shape")
            select ?2, ?3, ?4, ?5, ST_Area("shape", 0) / 1e6,
                   MbrMinX("shape"), MbrMinY("shape"), MbrMaxX("shape"), MbrMaxY("shape"),
                   "shape"
            from valid
            where "shape" is not null
            "#,
        geometry,
        kind,
        name,
        country,
        country_code,
    )
    .execute(executor)
    .await?;
    Ok(())
}

/// Work out again what every event with an area drawn stands for, and
/// report how many there are.
///
/// A transaction apiece: each event's measurement takes tens of
/// milliseconds, and the lot, held in one, would keep every other writer
/// waiting for seconds.
async fn rebuild_all() -> Result<usize, Error> {
    let ids = sqlx::query_scalar!(
        r#"select "event_id" as "id!" from events where "regions" is not null order by "event_id""#
    )
    .fetch_all(db())
    .await?;

    for id in &ids {
        let mut tx = Immediate::begin_with_retry(db(), None, None).await?;
        // One unusable shape should not cost the whole rebuild.
        match refresh_event_in(&mut tx, id).await {
            Ok(()) => tx.commit().await?,
            Err(e) => tracing::error!("Admin area refresh failed for event {id}: {e}"),
        }
    }
    prune().await?;

    Ok(ids.len())
}

/// Work out again what the event `event_id` stands for, against an open
/// transaction: only an event held in an area, with one drawn, stands for
/// anything. Nothing is written unless the answer is found.
pub async fn refresh_event_in(tx: &mut Immediate, event_id: &str) -> Result<(), Error> {
    let area = sqlx::query_scalar!(
        r#"select "regions" as "regions: Vec<u8>" from events
           where "event_id" = ? and "location_type" = ?"#,
        event_id,
        crate::project::location::IN_A_RANGE,
    )
    .fetch_optional(&mut *tx)
    .await?
    .flatten();

    let chosen = match area {
        Some(area) => representative(&mut *tx, &area).await?,
        None => Vec::new(),
    };

    sqlx::query!(
        r#"delete from event_admin_areas where "event_id" = ?"#,
        event_id
    )
    .execute(&mut *tx)
    .await?;
    for (admin_area_id, share) in chosen {
        sqlx::query!(
            r#"insert into event_admin_areas ("event_id", "admin_area_id", "share")
               values (?, ?, ?)"#,
            event_id,
            admin_area_id,
            share
        )
        .execute(&mut *tx)
        .await?;
    }
    Ok(())
}

/// Drop what's recorded for events with no area drawn, or no longer there,
/// which a rebuild would not otherwise visit.
async fn prune() -> Result<(), Error> {
    sqlx::query!(
        r#"
        delete from event_admin_areas
        where "event_id" not in (select "event_id" from events where "regions" is not null)
        "#
    )
    .execute(db())
    .await?;
    Ok(())
}

/// The states or countries `area` stands for, each with its share of the
/// area's land (all of it, for the one an area offshore stands for), the
/// largest first, by the rule this module describes: orrery's function
/// `representative_areas` (core 0326), step for step. Its land is measured
/// country by country, in degrees, so sea doesn't count; the sizes ranking
/// candidates, and how much of a country an area takes in, are on the
/// ground.
///
/// Each step is a query of its own, run only when the ones before it found
/// nothing: the search for the nearest coast, the costliest, only for an
/// area that touches no land.
async fn representative<C>(conn: &mut C, area: &[u8]) -> Result<Vec<(i64, f64)>, Error>
where
    C: ?Sized,
    for<'e> &'e mut C: SqliteExecutor<'e>,
{
    let land = sqlx::query_scalar!(
        r#"
        select coalesce(sum(ST_Area(ST_Intersection(a."shape", ?1))), 0.0) as "land!: f64"
        from admin_areas a
        where a."kind" = 'country'
          and a."min_x" <= MbrMaxX(?1) and a."max_x" >= MbrMinX(?1)
          and a."min_y" <= MbrMaxY(?1) and a."max_y" >= MbrMinY(?1)
        "#,
        area
    )
    .fetch_one(&mut *conn)
    .await?;

    if land == 0.0 {
        return Ok(coast(conn, area)
            .await?
            .into_iter()
            .map(|id| (id, 1.0))
            .collect());
    }
    if let Some(one) = covering(conn, area, land).await? {
        return Ok(vec![one]);
    }

    let countries = countries(conn, area, land).await?;
    let holding: Vec<&Country> = countries
        .iter()
        .filter(|country| country.piece.portion >= 0.1)
        .collect();
    if holding
        .iter()
        .map(|country| country.piece.portion)
        .sum::<f64>()
        <= 0.5
    {
        // Failing a few holding most of it, the five holding the most, as
        // countries.
        return Ok(countries
            .iter()
            .take(5)
            .map(|country| (country.piece.id, country.piece.portion))
            .collect());
    }

    // Each stands for its part of the area if that's at least half of the
    // country. Otherwise its states do, by the same test as the area's
    // countries: one holding nearly all of its part, or those holding a
    // tenth of it or more, when together they hold most of it; failing both,
    // it still does. An area across the Pacific Northwest is in Washington,
    // Oregon, Idaho, Montana, British Columbia and Alberta, one drawn around
    // North America in Canada and the United States.
    let mut chosen = Vec::new();
    for country in holding {
        let Country { piece, of_country } = *country;
        if of_country >= 0.5 {
            chosen.push((piece.id, piece.portion));
            continue;
        }
        let states = states(conn, area, land, piece.id).await?;
        chosen.extend(narrowed(piece, &states));
    }
    chosen.sort_by(|(a_id, a), (b_id, b)| b.total_cmp(a).then(a_id.cmp(b_id)));
    Ok(chosen)
}

/// A country's or a state's part of an area.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Piece {
    id: i64,

    /// Its share of the area's land.
    portion: f64,
}

/// A country's part of an area.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Country {
    piece: Piece,

    /// How much of the country the part is, on the ground.
    of_country: f64,
}

/// What the part of `country` its `states` divide stands for: the one
/// holding nearly all of it, else those holding a tenth or more when
/// together they hold most of it, else the country itself.
fn narrowed(country: Piece, states: &[Piece]) -> Vec<(i64, f64)> {
    let within = |state: &Piece| state.portion / country.portion;

    // `states` come largest first.
    if let Some(best) = states.first()
        && within(best) >= 0.95
    {
        return vec![(best.id, best.portion)];
    }
    let strong: Vec<&Piece> = states.iter().filter(|state| within(state) >= 0.1).collect();
    if strong.iter().map(|state| within(state)).sum::<f64>() > 0.5 {
        return strong
            .into_iter()
            .map(|state| (state.id, state.portion))
            .collect();
    }
    vec![(country.id, country.portion)]
}

/// The nearest country within 25 km of `area`, which touches no land, and
/// the nearest of its states within 25 km, if the data has any there.
///
/// Only one within a band of latitudes a quarter of a degree (at least
/// 27 km) wider than the area's can be: a band, unlike a box, holds across
/// the antimeridian.
async fn coast<C>(conn: &mut C, area: &[u8]) -> Result<Option<i64>, Error>
where
    C: ?Sized,
    for<'e> &'e mut C: SqliteExecutor<'e>,
{
    Ok(sqlx::query_scalar!(
        r#"
        with
          near as (
            select c."admin_area_id" as "id", c."shape",
                   c."min_x", c."min_y", c."max_x", c."max_y"
            from admin_areas c
            where c."kind" = 'country'
              and c."min_y" <= MbrMaxY(?1) + 0.25 and c."max_y" >= MbrMinY(?1) - 0.25
              and ST_Distance(c."shape", ?1, 1) <= 25000
            order by ST_Distance(c."shape", ?1, 1), c."admin_area_id"
            limit 1
          ),
          found as (
            select * from (
              select s."admin_area_id" as "id", 0 as "pick"
              from admin_areas s, near n
              where s."kind" = 'state'
                and s."min_x" <= n."max_x" and s."max_x" >= n."min_x"
                and s."min_y" <= n."max_y" and s."max_y" >= n."min_y"
                -- States name their countries differently from the
                -- countries themselves ("Czech Republic", "Czechia"), so a
                -- state is the country's when it lies inside it.
                and ST_Covers(n."shape", ST_PointOnSurface(s."shape"))
                and s."min_y" <= MbrMaxY(?1) + 0.25 and s."max_y" >= MbrMinY(?1) - 0.25
                and ST_Distance(s."shape", ?1, 1) <= 25000
              order by ST_Distance(s."shape", ?1, 1), s."admin_area_id"
              limit 1
            )
            union all
            select "id", 1 as "pick" from near
          )
        select "id" as "id!: i64" from found order by "pick" limit 1
        "#,
        area
    )
    .fetch_optional(&mut *conn)
    .await?)
}

/// The smallest state or country covering nearly all (95%) of `area`'s
/// `land`, with its share, capped at all of it: a simplified state can
/// stand a hair outside its simplified country. Only one at least nearly as
/// large as the land could.
async fn covering<C>(conn: &mut C, area: &[u8], land: f64) -> Result<Option<(i64, f64)>, Error>
where
    C: ?Sized,
    for<'e> &'e mut C: SqliteExecutor<'e>,
{
    let found = sqlx::query!(
        r#"
        select a."admin_area_id" as "id!: i64",
               min(ST_Area(ST_Intersection(a."shape", ?1)) / ?2, 1) as "share!: f64"
        from admin_areas a
        where a."min_x" <= MbrMaxX(?1) and a."max_x" >= MbrMinX(?1)
          and a."min_y" <= MbrMaxY(?1) and a."max_y" >= MbrMinY(?1)
          and a."square_km" >= 0.95 * (ST_Area(?1, 0) / 1e6) * ?2 / ST_Area(?1)
          and ST_Area(ST_Intersection(a."shape", ?1)) >= 0.95 * ?2
        order by a."square_km"
        limit 1
        "#,
        area,
        land
    )
    .fetch_optional(&mut *conn)
    .await?;
    Ok(found.map(|row| (row.id, row.share)))
}

/// The countries `area` takes in any of, with their shares of its `land`,
/// the largest first.
async fn countries<C>(conn: &mut C, area: &[u8], land: f64) -> Result<Vec<Country>, Error>
where
    C: ?Sized,
    for<'e> &'e mut C: SqliteExecutor<'e>,
{
    let rows = sqlx::query!(
        r#"
        with pieces as (
          select a."admin_area_id" as "id", a."square_km",
                 ST_Intersection(a."shape", ?1) as "piece"
          from admin_areas a
          where a."kind" = 'country'
            and a."min_x" <= MbrMaxX(?1) and a."max_x" >= MbrMinX(?1)
            and a."min_y" <= MbrMaxY(?1) and a."max_y" >= MbrMinY(?1)
        )
        select "id" as "id!: i64",
               ST_Area("piece") / ?2 as "portion!: f64",
               ST_Area("piece", 0) / 1e6 / "square_km" as "of_country!: f64"
        from pieces
        where ST_Area("piece") > 0
        order by ST_Area("piece") desc, "id"
        "#,
        area,
        land
    )
    .fetch_all(&mut *conn)
    .await?;
    Ok(rows
        .into_iter()
        .map(|row| Country {
            piece: Piece {
                id: row.id,
                portion: row.portion,
            },
            of_country: row.of_country,
        })
        .collect())
}

/// The states of `country` meeting `area`, with their shares of its
/// `land`, the largest first. A state is the country's when it lies inside
/// it, since states name their countries differently.
async fn states<C>(conn: &mut C, area: &[u8], land: f64, country: i64) -> Result<Vec<Piece>, Error>
where
    C: ?Sized,
    for<'e> &'e mut C: SqliteExecutor<'e>,
{
    let rows = sqlx::query!(
        r#"
        select s."admin_area_id" as "id!: i64",
               coalesce(ST_Area(ST_Intersection(s."shape", ?1)), 0.0) / ?2 as "portion!: f64"
        from admin_areas s, admin_areas c
        where c."admin_area_id" = ?3
          and s."kind" = 'state'
          and s."min_x" <= c."max_x" and s."max_x" >= c."min_x"
          and s."min_y" <= c."max_y" and s."max_y" >= c."min_y"
          and s."min_x" <= MbrMaxX(?1) and s."max_x" >= MbrMinX(?1)
          and s."min_y" <= MbrMaxY(?1) and s."max_y" >= MbrMinY(?1)
          and ST_Covers(c."shape", ST_PointOnSurface(s."shape"))
        order by 2 desc, 1
        "#,
        area,
        land,
        country
    )
    .fetch_all(&mut *conn)
    .await?;
    Ok(rows
        .into_iter()
        .map(|row| Piece {
            id: row.id,
            portion: row.portion,
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use assert2::check;

    use super::*;

    /// A country or state of `kind` named `name`, in `country`, covering
    /// the box from (`x0`, `y0`) to (`x1`, `y1`), in degrees.
    fn area(kind: &str, name: &str, country: &str, [x0, y0, x1, y1]: [f64; 4]) -> Feature {
        serde_json::from_value(serde_json::json!({
            "properties": {
                "kind": kind,
                "name": name,
                "country": country,
                "country_code": country.get(..2).unwrap_or_default().to_uppercase(),
            },
            "geometry": {
                "type": "Polygon",
                "coordinates": [[[x0, y0], [x1, y0], [x1, y1], [x0, y1], [x0, y0]]],
            },
        }))
        .unwrap()
    }

    /// The names of what the box from (`x0`, `y0`) to (`x1`, `y1`), in
    /// degrees, stands for among the areas `pool` holds, in order.
    async fn standing_for(pool: &sqlx::SqlitePool, [x0, y0, x1, y1]: [f64; 4]) -> Vec<String> {
        let shape: Vec<u8> = sqlx::query_scalar("select BuildMbr(?, ?, ?, ?, 4326)")
            .bind(x0)
            .bind(y0)
            .bind(x1)
            .bind(y1)
            .fetch_one(pool)
            .await
            .unwrap();
        named(pool, &shape).await
    }

    /// The names of what `shape` stands for among the areas `pool` holds,
    /// in order.
    async fn named(pool: &sqlx::SqlitePool, shape: &[u8]) -> Vec<String> {
        let chosen = representative(&mut *pool.acquire().await.unwrap(), shape)
            .await
            .unwrap();
        let mut names: Vec<String> = Vec::new();
        for (id, _) in chosen {
            names.push(
                sqlx::query_scalar("select name from admin_areas where admin_area_id = ?")
                    .bind(id)
                    .fetch_one(pool)
                    .await
                    .unwrap(),
            );
        }
        names
    }

    /// A world of Westland (with its states Hill, standing a hair over
    /// Westland's coast, as a simplified state can, and Dale), Eastland next
    /// to it, with no states, and a strip of tiny countries further east,
    /// all north of open sea.
    async fn world() -> sqlx::SqlitePool {
        let pool = crate::test_db::database(None).await;
        let mut world = vec![
            area("country", "Westland", "Westland", [0.0, 0.0, 10.0, 10.0]),
            area("state", "Hill", "Westland", [-0.1, 0.0, 4.0, 10.0]),
            area("state", "Dale", "Westland", [4.0, 0.0, 10.0, 10.0]),
            area("country", "Eastland", "Eastland", [10.0, 0.0, 20.0, 10.0]),
        ];
        for tiny in 0..20 {
            let x = 30.0 + f64::from(tiny);
            world.push(area(
                "country",
                &format!("Tiny {tiny}"),
                "Tiny",
                [x, 0.0, x + 1.0, 10.0],
            ));
        }
        for feature in &world {
            insert(&pool, feature).await.unwrap();
        }
        pool
    }

    /// What `box_` stands for in the [`world`], the largest share first.
    async fn stands_for(box_: [f64; 4]) -> Vec<String> {
        standing_for(&world().await, box_).await
    }

    #[tokio::test]
    async fn an_area_inside_a_state_stands_for_the_state() {
        check!(stands_for([1.0, 1.0, 3.0, 3.0]).await == ["Hill"]);
    }

    #[tokio::test]
    async fn an_area_over_states_stands_for_their_country() {
        check!(stands_for([1.0, 1.0, 8.0, 3.0]).await == ["Westland"]);
    }

    #[tokio::test]
    async fn the_sea_doesnt_count_against_a_coastal_area() {
        // Mostly sea, south of the coast, but all its land is in Hill.
        check!(stands_for([1.0, -20.0, 3.0, 1.0]).await == ["Hill"]);
    }

    #[tokio::test]
    async fn a_country_half_in_an_area_across_a_border_stands_for_its_part() {
        // All of Westland, and six tenths of Eastland.
        check!(stands_for([0.0, 0.0, 16.0, 10.0]).await == ["Westland", "Eastland"]);
    }

    #[tokio::test]
    async fn a_country_little_in_an_area_across_a_border_is_narrowed_to_its_states() {
        // A sliver of Westland, all in Dale, and of Eastland, which has no
        // states.
        check!(stands_for([8.0, 1.0, 14.0, 3.0]).await == ["Eastland", "Dale"]);
        // Westland's part split between Dale (three quarters) and Hill.
        check!(stands_for([2.0, 1.0, 14.0, 3.0]).await == ["Dale", "Eastland", "Hill"]);
    }

    #[tokio::test]
    async fn a_sliver_over_a_border_doesnt_count() {
        // A twentieth of its land is in Eastland.
        check!(stands_for([1.0, 1.0, 10.4, 3.0]).await == ["Westland"]);
    }

    #[tokio::test]
    async fn an_area_just_offshore_stands_for_the_nearest_state() {
        // About 6 km off Hill's coast.
        check!(stands_for([1.0, -0.1, 3.0, -0.05]).await == ["Hill"]);
        // About 6 km off Eastland's, which has no states.
        check!(stands_for([14.0, -0.1, 16.0, -0.05]).await == ["Eastland"]);
    }

    #[tokio::test]
    async fn an_area_further_out_to_sea_stands_for_nothing() {
        // About 55 km out.
        check!(stands_for([1.0, -1.0, 3.0, -0.5]).await.is_empty());
        check!(stands_for([1.0, -20.0, 3.0, -10.0]).await.is_empty());
    }

    #[tokio::test]
    async fn an_area_over_many_countries_stands_for_the_five_holding_most() {
        check!(
            stands_for([30.5, 1.0, 50.0, 3.0]).await
                == ["Tiny 1", "Tiny 2", "Tiny 3", "Tiny 4", "Tiny 5"]
        );
    }

    #[tokio::test]
    async fn a_share_is_at_most_all_of_the_land() {
        let pool = world().await;
        let shape: Vec<u8> = sqlx::query_scalar("select BuildMbr(-0.05, 1, 3, 3, 4326)")
            .fetch_one(&pool)
            .await
            .unwrap();

        let chosen = representative(&mut *pool.acquire().await.unwrap(), &shape)
            .await
            .unwrap();

        check!(chosen.len() == 1);
        check!(chosen[0].1 == 1.0);
    }

    /// Natural Earth's own shapes, every one stored, the few crossing
    /// themselves repaired, and an area drawn around Salem Sound standing
    /// for Massachusetts, one across the Pacific Northwest for its states
    /// and provinces, one around North America for its two largest
    /// countries, one around Western Europe for the five holding most of it,
    /// one just off Florida's coast for Florida, and one in mid-Atlantic for
    /// nothing, as orrery finds them.
    #[tokio::test]
    async fn the_data_loads_and_places_real_areas() {
        let pool = crate::test_db::database(None).await;
        let features = features().unwrap();
        for feature in &features {
            insert(&pool, feature).await.unwrap();
        }
        let (stored, invalid): (i64, i64) = sqlx::query_as(
            "select count(*), coalesce(sum(ST_IsValid(shape) is not 1), 0) from admin_areas",
        )
        .fetch_one(&pool)
        .await
        .unwrap();
        check!(stored == features.len() as i64);
        check!(invalid == 0);

        check!(standing_for(&pool, [-70.95, 42.45, -70.75, 42.55]).await == ["Massachusetts"]);
        check!(
            standing_for(&pool, [-125.0, 45.0, -110.0, 52.0]).await
                == [
                    "British Columbia",
                    "Washington",
                    "Montana",
                    "Alberta",
                    "Idaho",
                    "Oregon"
                ]
        );
        check!(
            standing_for(&pool, [-170.0, 15.0, -50.0, 84.0]).await
                == ["Canada", "United States of America"]
        );
        check!(
            standing_for(&pool, [-122.0, 32.0, -72.0, 47.0]).await == ["United States of America"]
        );
        // "What's in the Water?", in Estero Bay, which the simplified
        // coastline misses by a few hundred metres.
        let estero_bay: Vec<u8> = sqlx::query_scalar(
            "select MultiPolygonFromText('MULTIPOLYGON(((-81.956242 26.461392, \
             -81.967397 26.467081, -81.974776 26.464159, -81.957101 26.444934, \
             -81.915747 26.424014, -81.909741 26.418321, -81.894289 26.399725, \
             -81.88262 26.400494, -81.879703 26.40711, -81.890171 26.413111, \
             -81.890857 26.420034, -81.901839 26.431111, -81.918484 26.441263, \
             -81.93101 26.451107, -81.934614 26.450338, -81.942352 26.456155, \
             -81.956242 26.461392)))', 4326)",
        )
        .fetch_one(&pool)
        .await
        .unwrap();
        check!(named(&pool, &estero_bay).await == ["Florida"]);
        // Orrery's test of the same step: a box in the bay, 2.7 km off the
        // coast.
        check!(standing_for(&pool, [-81.93, 26.42, -81.92, 26.43]).await == ["Florida"]);
        check!(
            standing_for(&pool, [-40.0, 20.0, -35.0, 25.0])
                .await
                .is_empty()
        );
        check!(
            standing_for(&pool, [-10.0, 36.0, 30.0, 60.0]).await
                == ["France", "Spain", "Germany", "Poland", "United Kingdom"]
        );
    }

    #[test]
    fn the_data_is_natural_earths_countries_and_states() {
        let features = features().unwrap();
        let countries = features
            .iter()
            .filter(|feature| feature.properties.kind == AreaKind::Country)
            .count();

        check!(countries == 258);
        check!(features.len() - countries == 4589);
        check!(
            features
                .iter()
                .any(|feature| feature.properties.name == "Massachusetts"
                    && feature.properties.country_code == "US")
        );
    }
}
