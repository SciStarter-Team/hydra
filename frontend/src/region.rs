//! Which regions a project or event falls in.
//!
//! `regions` holds the vocabulary of named areas that region-scoped search is
//! expressed in, mirrored from orrery. `project_regions` and `event_regions`
//! cache, for each project and event, the ones its footprint reaches, so a
//! search joins a table instead of testing polygons per query.
//!
//! The caches are derived, never authored: everything that writes them goes
//! through [`refresh_project`] or [`refresh_event`], which share the one
//! statement of the matching rule, and [`rebuild_all`] redoes the lot when
//! the rule or a region polygon changes.

use anyhow::Error;
use common::{shared::db, transaction::Immediate};

/// How much of a footprint must lie inside a region to count as being in it.
///
/// Both SpatiaLite and PostGIS treat two shapes that share a single boundary
/// point as intersecting, and neither these polygons nor the ones project
/// managers draw are precise enough for that to carry meaning. On the
/// Australian state boundaries it put South Australian projects into
/// Queensland and Victorian results, because the state polygons themselves
/// overlap each other by a few hundred square kilometres along their shared
/// borders.
///
/// The share is measured against the smaller of the two shapes, so a small
/// project sitting inside a large state and a nationwide project covering a
/// small territory both read as a full match without either needing a special
/// case, while a polygon that merely smears across a border does not.
///
/// Kept deliberately equal to orrery's `Region.MIN_OVERLAP`. The two run the
/// same rule against the same polygons and are expected to agree; if one
/// changes, the other has to change with it, and both caches need rebuilding.
pub const MIN_OVERLAP: f64 = 0.005;

/// What the caches were built under, as the region sync records it: the
/// rule's threshold, which kinds of footprint they cover, and that the
/// shapes are matched as stored, valid (migration 20261209183336) and
/// lightened (migration 20261218174418).
///
/// The sync rebuilds the caches whenever this differs from what it last
/// recorded, so a change to any of them -- a new [`MIN_OVERLAP`], a kind of
/// footprint the caches did not cover before, shapes repaired differently --
/// fills them without anybody running anything.
pub fn rule() -> String {
    format!(
        "{MIN_OVERLAP}; projects, events; global has no footprint; stored valid; stored lightened"
    )
}

/// A project's or event's stored location: what it says about where it
/// happens, and the shapes it carries, as SpatiaLite blobs.
#[derive(Debug, Default)]
struct Placement {
    location_type: String,
    coverage: Option<Vec<u8>>,
    point: Option<Vec<u8>>,
}

impl Placement {
    /// The coverage and point that place it in regions, or `None` when
    /// nothing does.
    ///
    /// Something that can be done anywhere is in no region in particular,
    /// whatever shapes it still carries: a point left over from before it
    /// went global, or a coverage drawn around the whole world. Counting
    /// those put iNaturalist in South Australia and eBird in Western
    /// Australia, so an exchange listed them as local with its "include
    /// global" box unticked. An exchange reaches global projects through
    /// that box instead. Orrery's `RegionFootprint` follows the same rule.
    fn footprint(self) -> Option<(Option<Vec<u8>>, Option<Vec<u8>>)> {
        if self.location_type == crate::project::location::ANYWHERE {
            return None;
        }

        if self.coverage.is_none() && self.point.is_none() {
            return None;
        }

        Some((self.coverage, self.point))
    }
}

/// What has a footprint the caches record.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Footprint {
    Project,
    Event,
}

impl Footprint {
    const ALL: [Footprint; 2] = [Footprint::Project, Footprint::Event];

    /// Where the one with this id is placed, or `None` when there is no such
    /// one.
    async fn placement(self, tx: &mut Immediate, id: &str) -> Result<Option<Placement>, Error> {
        Ok(match self {
            Footprint::Project => sqlx::query!(
                r#"
                select "location_type",
                       "regions" as "regions: Vec<u8>",
                       "point" as "point: Vec<u8>"
                from projects where "project_id" = ?
                "#,
                id
            )
            .fetch_optional(&mut *tx)
            .await?
            .map(|row| Placement {
                location_type: row.location_type,
                coverage: row.regions,
                point: row.point,
            }),

            Footprint::Event => sqlx::query!(
                r#"
                select "location_type",
                       "regions" as "regions: Vec<u8>",
                       "point" as "point: Vec<u8>"
                from events where "event_id" = ?
                "#,
                id
            )
            .fetch_optional(&mut *tx)
            .await?
            .map(|row| Placement {
                location_type: row.location_type,
                coverage: row.regions,
                point: row.point,
            }),
        })
    }

    /// Replace the cached regions of the one with this id.
    async fn store(self, tx: &mut Immediate, id: &str, region_ids: &[i64]) -> Result<(), Error> {
        match self {
            Footprint::Project => {
                sqlx::query!(r#"delete from project_regions where "project_id" = ?"#, id)
                    .execute(&mut *tx)
                    .await?;

                for region_id in region_ids {
                    sqlx::query!(
                        r#"insert into project_regions ("project_id", "region_id") values (?, ?)"#,
                        id,
                        region_id
                    )
                    .execute(&mut *tx)
                    .await?;
                }
            }

            Footprint::Event => {
                sqlx::query!(r#"delete from event_regions where "event_id" = ?"#, id)
                    .execute(&mut *tx)
                    .await?;

                for region_id in region_ids {
                    sqlx::query!(
                        r#"insert into event_regions ("event_id", "region_id") values (?, ?)"#,
                        id,
                        region_id
                    )
                    .execute(&mut *tx)
                    .await?;
                }
            }
        }

        Ok(())
    }

    /// Everything of this kind that carries any shape, by id.
    ///
    /// Broader than what has a footprint: a global one carrying a shape is
    /// visited too, so that the rebuild clears whatever it was cached under
    /// before [`Placement::footprint`] stopped counting it.
    async fn with_footprints(self) -> Result<Vec<String>, Error> {
        Ok(match self {
            Footprint::Project => {
                sqlx::query_scalar!(
                    r#"
                    select "project_id" as "id!"
                    from projects
                    where "regions" is not null or "point" is not null
                    order by "project_id"
                    "#
                )
                .fetch_all(db())
                .await?
            }

            Footprint::Event => {
                sqlx::query_scalar!(
                    r#"
                    select "event_id" as "id!"
                    from events
                    where "regions" is not null or "point" is not null
                    order by "event_id"
                    "#
                )
                .fetch_all(db())
                .await?
            }
        })
    }

    /// Drop the cached rows of whatever of this kind no longer carries any
    /// shape, or no longer exists, which a rebuild would not otherwise
    /// visit.
    async fn prune(self) -> Result<(), Error> {
        match self {
            Footprint::Project => {
                sqlx::query!(
                    r#"
                    delete from project_regions
                    where "project_id" not in (
                      select "project_id" from projects
                      where "regions" is not null or "point" is not null
                    )
                    "#
                )
                .execute(db())
                .await?;
            }

            Footprint::Event => {
                sqlx::query!(
                    r#"
                    delete from event_regions
                    where "event_id" not in (
                      select "event_id" from events
                      where "regions" is not null or "point" is not null
                    )
                    "#
                )
                .execute(db())
                .await?;
            }
        }

        Ok(())
    }

    fn noun(self) -> &'static str {
        match self {
            Footprint::Project => "project",
            Footprint::Event => "event",
        }
    }
}

/// Recompute which regions one project falls in.
///
/// Cheap enough to run on every save that could have moved a footprint: it
/// measures one footprint against the region list rather than the region
/// list against the catalogue.
///
/// Two places write what a project's footprint is made of -- its
/// geometry, and the `location_type` that decides whether the geometry
/// counts -- and both call this: `ProjectAll::save_to_database` for a
/// whole-project save, and the `Point`, `Regions` and `LocationType` field
/// savers for a single edited field, a point derived from an address among
/// them (`geocode::repin_project`). A third writer would need to call it
/// too.
pub async fn refresh_project(project_id: &str) -> Result<(), Error> {
    refresh(Footprint::Project, project_id).await
}

/// Recompute which regions one event falls in, as [`refresh_project`] does
/// for a project, and what its area stands for
/// ([`crate::admin_area::refresh_event_in`]).
///
/// The writers of an event's footprint mirror a project's, and all of them
/// call this: `EventAll::save_to_database`, `EventLocation::save`, and the
/// `Point`, `Regions` and `LocationType` field savers, a point derived from
/// an address among them (`geocode::repin_event`).
pub async fn refresh_event(event_id: &str) -> Result<(), Error> {
    refresh(Footprint::Event, event_id).await
}

async fn refresh(kind: Footprint, id: &str) -> Result<(), Error> {
    let mut tx = Immediate::begin_with_retry(db(), None, None).await?;

    refresh_in(&mut tx, kind, id).await?;

    // What an event's area stands for is worked out from the same footprint,
    // so whatever writes one has it worked out again too. It doesn't depend
    // on the regions, so a rebuild of their matches leaves it be. Without
    // it, the event's page gives search engines its area's name alone; the
    // regions are worth keeping all the same.
    if kind == Footprint::Event
        && let Err(e) = crate::admin_area::refresh_event_in(&mut tx, id).await
    {
        tracing::error!("Admin area refresh failed for event {id}: {e}");
    }

    tx.commit().await?;

    Ok(())
}

/// Recompute one footprint's regions against an open transaction.
///
/// Split out so a whole-catalogue rebuild can hold one transaction across
/// everything rather than paying a commit each, while both paths run the
/// same statement.
async fn refresh_in(tx: &mut Immediate, kind: Footprint, id: &str) -> Result<(), Error> {
    let footprint = kind.placement(tx, id).await?.and_then(Placement::footprint);

    let region_ids = match footprint {
        Some((coverage, point)) => matching_regions(tx, coverage, point).await?,
        None => Vec::new(),
    };

    kind.store(tx, id, &region_ids).await
}

/// The regions a footprint falls in, by the one statement of the matching
/// rule, which projects and events share.
///
/// A footprint earns a region when its point falls inside it, or when its
/// coverage shares a real part of the smaller of the two shapes with it.
///
/// Either shape wholly inside the other short-circuits the measurement,
/// which is also the common case: most coverage polygons were picked from
/// this very list, or drawn around the whole world.
async fn matching_regions(
    tx: &mut Immediate,
    coverage: Option<Vec<u8>>,
    point: Option<Vec<u8>>,
) -> Result<Vec<i64>, Error> {
    Ok(sqlx::query_scalar!(
        r#"
        with footprint as (
          select ?1 as "coverage", ?2 as "pt"
        )
        select r."region_id" as "region_id!"
        from footprint, regions r
        where
          (footprint."pt" is not null and ST_Intersects(footprint."pt", r."value"))
          or (
            footprint."coverage" is not null
            and ST_Intersects(footprint."coverage", r."value")
            and (
              ST_CoveredBy(footprint."coverage", r."value")
              or ST_CoveredBy(r."value", footprint."coverage")
              or ST_Area(ST_Intersection(footprint."coverage", r."value"))
                 >= ?3 * min(
                      ST_Area(footprint."coverage"),
                      ST_Area(r."value")
                    )
            )
          )
        order by r."region_id"
        "#,
        coverage,
        point,
        MIN_OVERLAP,
    )
    .fetch_all(&mut *tx)
    .await?)
}

/// Recompute both caches, and report how many projects and events were
/// examined.
///
/// Wanted after a region polygon moves or after [`rule`] changes, neither of
/// which any single save would notice.
pub async fn rebuild_all() -> Result<usize, Error> {
    let mut examined = 0;

    for kind in Footprint::ALL {
        let ids = kind.with_footprints().await?;
        let mut failed = 0;

        // One transaction for the lot: a commit apiece would cost more than
        // the geometry does.
        let mut tx = Immediate::begin_with_retry(db(), None, None).await?;

        for id in ids.iter() {
            // One unusable polygon should not cost the whole rebuild.
            if let Err(err) = refresh_in(&mut tx, kind, id).await {
                failed += 1;
                tracing::error!("Region refresh failed for {} {id}: {err}", kind.noun());
            }
        }

        tx.commit().await?;

        kind.prune().await?;

        tracing::info!(
            "Rebuilt region matches for {} {}s, {failed} failed",
            ids.len(),
            kind.noun()
        );

        examined += ids.len();
    }

    Ok(examined)
}

/// The digest held for a region, or `None` if we have never seen it.
///
/// Read before fetching a shape, so an unchanged polygon costs an index
/// lookup rather than a megabyte of transfer.
pub async fn digest_of(region_id: i64) -> Result<Option<String>, Error> {
    Ok(sqlx::query_scalar!(
        r#"select "digest" from regions where "region_id" = ?"#,
        region_id
    )
    .fetch_optional(db())
    .await?)
}

/// Record a region's shape, reporting whether it is new or has moved.
///
/// `digest` is orrery's md5 of the EWKT, carried across so a sync pass can
/// tell an unchanged polygon from one worth ten megabytes of transfer.
pub async fn store(region_id: i64, name: &str, digest: &str, ewkt: &str) -> Result<bool, Error> {
    let held: Option<String> = sqlx::query_scalar!(
        r#"select "digest" from regions where "region_id" = ?"#,
        region_id
    )
    .fetch_optional(db())
    .await?;

    if held.as_deref() == Some(digest) {
        return Ok(false);
    }

    sqlx::query!(
        r#"
        insert or replace into regions ("region_id", "name", "digest", "value")
        values (?, ?, ?, GeomFromEWKT(?))
        "#,
        region_id,
        name,
        digest,
        ewkt,
    )
    .execute(db())
    .await?;

    Ok(true)
}

/// Drop regions orrery no longer has, and say how many went.
///
/// A region that disappears upstream has to disappear here too, or a search
/// keeps offering an area nobody can be in any more.
pub async fn retain_only(region_ids: &[i64]) -> Result<usize, Error> {
    let held: Vec<i64> = sqlx::query_scalar!(r#"select "region_id" from regions"#)
        .fetch_all(db())
        .await?;

    let mut dropped = 0;

    for region_id in held.into_iter().filter(|id| !region_ids.contains(id)) {
        sqlx::query!(
            r#"delete from project_regions where "region_id" = ?"#,
            region_id
        )
        .execute(db())
        .await?;

        sqlx::query!(
            r#"delete from event_regions where "region_id" = ?"#,
            region_id
        )
        .execute(db())
        .await?;

        sqlx::query!(r#"delete from regions where "region_id" = ?"#, region_id)
            .execute(db())
            .await?;

        dropped += 1;
    }

    Ok(dropped)
}

/// Every region, as (id, name), for offering a choice of them.
pub async fn all() -> Result<Vec<(i64, String)>, Error> {
    Ok(
        sqlx::query!(r#"select "region_id", "name" from regions order by "name""#)
            .fetch_all(db())
            .await?
            .into_iter()
            .map(|row| (row.region_id, row.name))
            .collect(),
    )
}

/// The regions named by these search phrases, as ids.
///
/// The exchange offers regions as tick-boxes whose value is the region's
/// name, so a search arrives carrying names rather than ids. Phrases that
/// name no region are left for the text search to deal with.
pub async fn ids_for_names(names: &[String]) -> Result<Vec<(i64, String)>, Error> {
    let mut found = Vec::new();

    for name in names.iter().filter(|name| !name.trim().is_empty()) {
        let region: Option<(i64, String)> =
            sqlx::query_as(r#"select "region_id", "name" from regions where "name" = ?"#)
                .bind(name)
                .fetch_optional(db())
                .await?;

        if let Some(region) = region {
            found.push(region);
        }
    }

    Ok(found)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::project::location::{ANYWHERE, AT_AN_ADDRESS, IN_A_RANGE};
    use assert2::check;

    fn placement(location_type: &str, coverage: bool, point: bool) -> Placement {
        Placement {
            location_type: location_type.to_string(),
            coverage: coverage.then(|| vec![1]),
            point: point.then(|| vec![2]),
        }
    }

    #[test]
    fn a_global_placement_has_no_footprint_whatever_shapes_it_carries() {
        for (coverage, point) in [(true, true), (true, false), (false, true), (false, false)] {
            check!(placement(ANYWHERE, coverage, point).footprint().is_none());
        }
    }

    #[test]
    fn a_placed_one_keeps_its_shapes_as_its_footprint() {
        for location_type in [IN_A_RANGE, AT_AN_ADDRESS, ""] {
            check!(
                placement(location_type, true, false).footprint() == Some((Some(vec![1]), None))
            );
            check!(
                placement(location_type, false, true).footprint() == Some((None, Some(vec![2])))
            );
            check!(
                placement(location_type, true, true).footprint()
                    == Some((Some(vec![1]), Some(vec![2])))
            );
        }
    }

    #[test]
    fn without_shapes_there_is_no_footprint() {
        check!(placement(IN_A_RANGE, false, false).footprint().is_none());
    }

    /// The migration that makes every polygon valid when it is stored.
    const VALID_POLYGONS: i64 = 20261209183336;

    /// A ring crossing itself: two triangles meeting at (1 1).
    const BOWTIE: &str = "MULTIPOLYGON(((0 0, 2 2, 2 0, 0 2, 0 0)))";
    const TWO_TRIANGLES: &str = "MULTIPOLYGON(((1 1, 0 0, 0 2, 1 1)), ((1 1, 2 2, 2 0, 1 1)))";

    /// A ring with no area at all.
    const FLAT: &str = "MULTIPOLYGON(((0 0, 1 1, 2 2, 0 0)))";

    const SQUARE: &str = "MULTIPOLYGON(((0 0, 1 0, 1 1, 0 1, 0 0)))";

    fn shape(text: &str) -> String {
        format!("MultiPolygonFromText('{text}', 4326)")
    }

    /// The shape stored in `column` of the row of `table` whose `key` is
    /// `id`, as WKT.
    async fn stored(
        pool: &sqlx::SqlitePool,
        table: &str,
        column: &str,
        key: &str,
        id: &str,
    ) -> Option<String> {
        // The tests' own fixed SQL.
        sqlx::query_scalar(sqlx::AssertSqlSafe(format!(
            "SELECT AsText({column}) FROM {table} WHERE {key} = ?"
        )))
        .bind(id)
        .fetch_one(pool)
        .await
        .unwrap()
    }

    async fn add_region(pool: &sqlx::SqlitePool, region_id: i64, text: &str) {
        // The tests' own fixed SQL.
        sqlx::query(sqlx::AssertSqlSafe(format!(
            "INSERT INTO regions (region_id, name, digest, value) VALUES (?, ?, '', {})",
            shape(text)
        )))
        .bind(region_id)
        .bind(format!("region {region_id}"))
        .execute(pool)
        .await
        .unwrap();
    }

    #[tokio::test]
    async fn the_polygons_already_stored_are_made_valid() {
        use crate::search::fixtures::{add_event, add_project};

        let pool = crate::test_db::database(Some(VALID_POLYGONS)).await;
        add_project(
            &pool,
            "bowtie",
            "Bowtie",
            &format!("regions = {}", shape(BOWTIE)),
        )
        .await;
        add_project(&pool, "flat", "Flat", &format!("regions = {}", shape(FLAT))).await;
        add_event(
            &pool,
            "bowtie-event",
            "Bowtie",
            1,
            &format!("regions = {}", shape(BOWTIE)),
        )
        .await;
        add_region(&pool, 1, BOWTIE).await;

        crate::test_db::migrate(&pool, |version| version >= VALID_POLYGONS).await;

        let regions = |table, key, id| stored(&pool, table, "regions", key, id);
        check!(regions("projects", "project_id", "bowtie").await.as_deref() == Some(TWO_TRIANGLES));
        check!(regions("projects", "project_id", "flat").await == None);
        check!(
            regions("events", "event_id", "bowtie-event")
                .await
                .as_deref()
                == Some(TWO_TRIANGLES)
        );
        check!(
            stored(&pool, "regions", "value", "region_id", "1")
                .await
                .as_deref()
                == Some(TWO_TRIANGLES)
        );
    }

    #[tokio::test]
    async fn a_polygon_is_made_valid_whoever_stores_it() {
        use crate::search::fixtures::{add_event, add_project, update};

        let pool = crate::test_db::database(None).await;

        // Written whole, as the sync and the API do.
        add_project(
            &pool,
            "bowtie",
            "Bowtie",
            &format!("regions = {}", shape(BOWTIE)),
        )
        .await;
        add_region(&pool, 1, BOWTIE).await;
        // Changed afterwards, as an edit does.
        add_event(
            &pool,
            "bowtie-event",
            "Bowtie",
            1,
            &format!("regions = {}", shape(SQUARE)),
        )
        .await;
        update(
            &pool,
            "events",
            "event_id",
            "bowtie-event",
            &format!("regions = {}", shape(BOWTIE)),
        )
        .await;
        add_project(&pool, "flat", "Flat", &format!("regions = {}", shape(FLAT))).await;
        // A valid one is kept exactly as written.
        add_project(
            &pool,
            "square",
            "Square",
            &format!("regions = {}", shape(SQUARE)),
        )
        .await;

        let regions = |table, key, id| stored(&pool, table, "regions", key, id);
        check!(regions("projects", "project_id", "bowtie").await.as_deref() == Some(TWO_TRIANGLES));
        check!(
            regions("events", "event_id", "bowtie-event")
                .await
                .as_deref()
                == Some(TWO_TRIANGLES)
        );
        check!(regions("projects", "project_id", "flat").await == None);
        check!(
            regions("projects", "project_id", "square").await.as_deref()
                == Some("MULTIPOLYGON(((0 0, 1 0, 1 1, 0 1, 0 0)))")
        );
        check!(
            stored(&pool, "regions", "value", "region_id", "1")
                .await
                .as_deref()
                == Some(TWO_TRIANGLES)
        );
    }

    /// The migration that stores every project's and event's area lightened.
    const LIGHTENED_AREAS: i64 = 20261218174418;

    /// A circle about 220 km across, its outline 2,000 points long, as an
    /// outline from a place search can be.
    const HEAVY: &str = "ST_Multi(ST_Buffer(MakePoint(-71.5, 43.5, 4326), 1.0, 500))";

    /// A circle about 200 m across, as finely drawn: a neighbourhood.
    const SMALL: &str = "ST_Multi(ST_Buffer(MakePoint(-71.5, 43.5, 4326), 0.001, 500))";

    /// What `column` of the row of `table` whose `key` is `id` holds, by the
    /// SQL `measure` of it.
    async fn measured<T>(
        pool: &sqlx::SqlitePool,
        measure: &str,
        table: &str,
        key: &str,
        id: &str,
    ) -> T
    where
        T: Send + Unpin + for<'r> sqlx::Decode<'r, sqlx::Sqlite> + sqlx::Type<sqlx::Sqlite>,
    {
        // The tests' own fixed SQL.
        sqlx::query_scalar(sqlx::AssertSqlSafe(format!(
            "SELECT {measure} FROM {table} WHERE {key} = ?"
        )))
        .bind(id)
        .fetch_one(pool)
        .await
        .unwrap()
    }

    async fn points(pool: &sqlx::SqlitePool, table: &str, key: &str, id: &str) -> i64 {
        measured(pool, "ST_NPoints(regions)", table, key, id).await
    }

    #[tokio::test]
    async fn an_area_is_stored_lightened_whoever_stores_it() {
        use crate::search::fixtures::{add_event, add_project, update};

        let pool = crate::test_db::database(None).await;

        // Written whole, as the sync and the API do.
        add_project(&pool, "heavy", "Heavy", &format!("regions = {HEAVY}")).await;
        // Changed afterwards, as an edit does.
        add_event(
            &pool,
            "heavy-event",
            "Heavy",
            1,
            &format!("regions = {}", shape(SQUARE)),
        )
        .await;
        update(
            &pool,
            "events",
            "event_id",
            "heavy-event",
            &format!("regions = {HEAVY}"),
        )
        .await;
        add_project(&pool, "small", "Small", &format!("regions = {SMALL}")).await;

        check!(points(&pool, "projects", "project_id", "heavy").await < 100);
        check!(points(&pool, "events", "event_id", "heavy-event").await < 100);

        // The outline moved by no more than the tolerance, 0.05 degrees.
        let moved: f64 = measured(
            &pool,
            &format!("HausdorffDistance(regions, {HEAVY})"),
            "projects",
            "project_id",
            "heavy",
        )
        .await;
        check!(moved <= 0.05 + 1e-9);

        // A small area is simplified by 1% of its width instead, so it keeps
        // the shape it was drawn with.
        let small_points = points(&pool, "projects", "project_id", "small").await;
        check!(small_points < 2001);
        check!(small_points > 4);
        let moved: f64 = measured(
            &pool,
            &format!("HausdorffDistance(regions, {SMALL})"),
            "projects",
            "project_id",
            "small",
        )
        .await;
        check!(moved <= 0.01 * 0.002 + 1e-9);

        let valid: i64 = measured(
            &pool,
            "ST_IsValid(regions)",
            "projects",
            "project_id",
            "heavy",
        )
        .await;
        check!(valid == 1);
        check!(
            measured::<String>(
                &pool,
                "GeometryType(regions)",
                "projects",
                "project_id",
                "heavy"
            )
            .await
                == "MULTIPOLYGON"
        );

        // The regions themselves are orrery's vocabulary, stored as orrery
        // sends them.
        // The tests' own fixed SQL.
        sqlx::query(sqlx::AssertSqlSafe(format!(
            "INSERT INTO regions (region_id, name, digest, value) VALUES (9, 'heavy', '', {HEAVY})"
        )))
        .execute(&pool)
        .await
        .unwrap();
        let region_points: i64 =
            measured(&pool, "ST_NPoints(value)", "regions", "region_id", "9").await;
        check!(region_points == 2001);

        check!(
            sqlx::query_scalar::<_, i64>("SELECT count(*) FROM area_lightening")
                .fetch_one(&pool)
                .await
                .unwrap()
                == 0
        );
    }

    #[tokio::test]
    async fn lightening_a_lightened_area_changes_nothing() {
        use crate::search::fixtures::{add_project, update};

        let pool = crate::test_db::database(None).await;
        add_project(&pool, "heavy", "Heavy", &format!("regions = {HEAVY}")).await;
        let once: Vec<u8> = measured(&pool, "regions", "projects", "project_id", "heavy").await;

        update(
            &pool,
            "projects",
            "project_id",
            "heavy",
            "regions = regions",
        )
        .await;

        let twice: Vec<u8> = measured(&pool, "regions", "projects", "project_id", "heavy").await;
        check!(once == twice);
    }

    #[tokio::test]
    async fn the_areas_already_stored_are_lightened() {
        use crate::search::fixtures::{add_event, add_project};

        let pool = crate::test_db::database(Some(LIGHTENED_AREAS)).await;
        add_project(&pool, "heavy", "Heavy", &format!("regions = {HEAVY}")).await;
        add_event(
            &pool,
            "heavy-event",
            "Heavy",
            1,
            &format!("regions = {HEAVY}"),
        )
        .await;
        check!(points(&pool, "projects", "project_id", "heavy").await == 2001);

        crate::test_db::migrate(&pool, |version| version >= LIGHTENED_AREAS).await;

        check!(points(&pool, "projects", "project_id", "heavy").await < 100);
        check!(points(&pool, "events", "event_id", "heavy-event").await < 100);
    }
}
