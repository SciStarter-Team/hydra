//! What has been logged about one project since the snapshot's last day,
//! counted by the snapshot's own functions over a narrower [`Scope`], for
//! the project's stats to be as of now.
//!
//! The snapshot reads every log in full, which takes seconds. This reads
//! only one project's rows logged from the day after the snapshot's last
//! on: the write-ahead log, which holds the last few hours, and the Parquet
//! compacted since, which DataFusion finds by the rows' times without
//! reading the rest. That is cheap enough to do on every request.
//!
//! A row logged late, dated on or before the snapshot's last day but
//! arriving after the snapshot was built, as orrery's syncs can deliver
//! them, is counted by neither until the next snapshot: the logs keep no
//! record of when a row arrived, only of when what it records happened.

use std::collections::{HashMap, HashSet};

use anyhow::Result;
use common::message::project_stats::ProjectSlugs;
use datafusion::prelude::SessionContext;
use jiff::civil::Date;
use sqlx::SqlitePool;
use ulid::Ulid;

use super::snapshot::{self, Scope, Tallies};

/// What has been logged about `project` from the day after `through` to
/// `today`: its views, visits, shares and contributions, day by day. A
/// visit counts only from someone the snapshot doesn't already count as a
/// visitor, since a visit is a person's first click through.
pub(super) async fn since(
    ctx: &SessionContext,
    pool: &SqlitePool,
    project: ProjectSlugs,
    through: Date,
    today: Date,
) -> Result<Tallies> {
    let project_id = project.project_id;
    let mut tallies = Tallies::new(today, vec![project])?;
    let Some(scope) = scope(project_id, through, today)? else {
        return Ok(tallies);
    };

    let native = snapshot::native_since().await?;
    let native = native.as_deref();

    snapshot::count_views(ctx, &mut tallies, native, scope).await?;
    snapshot::gather_visits(ctx, &mut tallies, native, scope).await?;
    forget_known_visitors(pool, &mut tallies, project_id).await?;
    tallies.count_visitors();
    snapshot::count_shares(ctx, &mut tallies, native, scope).await?;
    snapshot::count_contributions(ctx, &mut tallies, scope).await?;

    Ok(tallies)
}

/// What each signed-in participant has contributed to `project_id` from the
/// day after `through` to `today`, and when they last did.
pub(super) async fn contributions_since(
    ctx: &SessionContext,
    project_id: Ulid,
    through: Date,
    today: Date,
) -> Result<HashMap<Ulid, (i64, String)>> {
    let project = ProjectSlugs {
        project_id,
        published: true,
        slugs: Vec::new(),
    };
    let mut tallies = Tallies::new(today, vec![project])?;
    if let Some(scope) = scope(project_id, through, today)? {
        snapshot::gather_participants(ctx, &mut tallies, scope).await?;
    }

    Ok(tallies
        .participants
        .into_iter()
        .map(|(_, user, contributions, last)| (user, (contributions, last)))
        .collect())
}

/// The scope of what `project_id` has logged from the day after `through`
/// on; `None` if that day is after `today`.
fn scope(project_id: Ulid, through: Date, today: Date) -> Result<Option<Scope>> {
    let from = through.tomorrow()?;
    Ok((from <= today).then_some(Scope::Since {
        project: project_id,
        from,
    }))
}

/// Leave out of `tallies`' visitors to `project_id` those the snapshot
/// already counts.
async fn forget_known_visitors(
    pool: &SqlitePool,
    tallies: &mut Tallies,
    project_id: Ulid,
) -> Result<()> {
    if tallies.visitors.is_empty() {
        return Ok(());
    }

    let project = project_id.to_string();
    let users: Vec<String> = tallies
        .visitors
        .keys()
        .map(|(_, user)| user.to_string())
        .collect();
    let users = serde_json::to_string(&users)?;

    let known: HashSet<Ulid> = sqlx::query_scalar!(
        r#"SELECT "user_id" FROM "project_stats_visitors"
           WHERE "project_id" = ? AND "user_id" IN (SELECT "value" FROM json_each(?))"#,
        project,
        users,
    )
    .fetch_all(pool)
    .await?
    .into_iter()
    .filter_map(|user| user.parse().ok())
    .collect();

    tallies
        .visitors
        .retain(|(project, user), _| *project != project_id || !known.contains(user));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use assert2::check;
    use common::message::project_stats::Measure;

    use crate::project_stats::snapshot::Series;

    const BEES: &str = "01HQ3Z8Y6V2N4J5K7M8P9R0P01";
    const ADA: &str = "01HQ3Z8Y6V2N4J5K7M8P9R0S1A";
    const BEA: &str = "01HQ3Z8Y6V2N4J5K7M8P9R0S1B";

    #[test]
    fn nothing_is_since_a_snapshot_of_today() {
        let bees: Ulid = BEES.parse().unwrap();
        let today = Date::constant(2026, 11, 17);

        check!(scope(bees, today, today).unwrap() == None);
        check!(
            scope(bees, Date::constant(2026, 11, 16), today).unwrap()
                == Some(Scope::Since {
                    project: bees,
                    from: today,
                })
        );
    }

    #[tokio::test]
    async fn a_click_since_the_snapshot_is_a_visit_only_from_someone_new() {
        let pool = sqlx::sqlite::SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .unwrap();
        sqlx::migrate!().run(&pool).await.unwrap();

        // Ada first clicked through before the snapshot's last day; Bea
        // first clicks through today.
        sqlx::query("INSERT INTO project_stats_visitors VALUES (?, ?, '2026-11-02T00:00:00Z', 0)")
            .bind(BEES)
            .bind(ADA)
            .execute(&pool)
            .await
            .unwrap();

        let bees: Ulid = BEES.parse().unwrap();
        let project = ProjectSlugs {
            project_id: bees,
            published: true,
            slugs: vec![String::from("bee-count")],
        };
        let mut tallies = Tallies::new(Date::constant(2026, 11, 17), vec![project]).unwrap();
        for user in [ADA, BEA] {
            tallies
                .visitors
                .insert((bees, user.parse().unwrap()), "2026-11-17T09:00:00Z".into());
        }

        forget_known_visitors(&pool, &mut tallies, bees)
            .await
            .unwrap();
        tallies.count_visitors();

        check!(tallies.visitors.len() == 1);
        check!(tallies.visitors.contains_key(&(bees, BEA.parse().unwrap())));
        check!(tallies.totals[&(Series::Measure(Measure::Visits), bees)].all_time == 1);
        check!(tallies.days[&(bees, String::from("2026-11-17"))].visits == 1);
    }
}
