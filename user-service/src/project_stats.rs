//! The parts of each project's stats this service holds: who has joined
//! it, when its current saves were made, what those who said they didn't
//! join said, and what is known about the accounts that view it. The log
//! service builds its daily snapshot of every project from the paged feeds
//! here, and reads one project's figures as they stand when its stats are
//! asked for (`user.stats.project`). See `common::message::project_stats`.

use std::collections::HashMap;

use anyhow::Error;
use async_nats::service::Request;
use common::{
    message::project_stats::{
        DayTally, Gender, JoinPair, PageRequest, Person, ProjectFigures, ProjectFiguresRequest,
        Reason, Save,
    },
    service::decode_structured_message,
    shared::db,
    timestring::TimeString,
};
use sqlx::SqlitePool;
use ulid::Ulid;

/// `user.stats.primary_since`: when hydra became the primary site, from
/// which on the views, visits and shares it logs are real traffic rather
/// than testing. `None` until it has.
pub async fn primary_since(_req: &Request) -> Result<Option<TimeString>, Error> {
    crate::primary_since::read(db()).await
}

/// The most rows any page holds, whatever the caller asks for, so that a
/// page fits in one NATS message.
const MOST: u32 = 5_000;

/// `user.stats.joins`: every join, by account and then project.
pub async fn joins(req: &Request) -> Result<Vec<JoinPair>, Error> {
    let page: PageRequest<(Ulid, Ulid)> = decode_structured_message(req.message.clone())?;
    joins_page(db(), page).await
}

async fn joins_page(
    pool: &SqlitePool,
    page: PageRequest<(Ulid, Ulid)>,
) -> Result<Vec<JoinPair>, Error> {
    let (user, project) = page
        .after
        .map(|(user, project)| (user.to_string(), project.to_string()))
        .unwrap_or_default();
    let limit = page.limit.min(MOST);

    let rows = sqlx::query!(
        r#"SELECT "user_id", "project_id", "when"
           FROM "project_joins"
           WHERE ("user_id", "project_id") > (?, ?)
           ORDER BY "user_id", "project_id"
           LIMIT ?"#,
        user,
        project,
        limit,
    )
    .fetch_all(pool)
    .await?;

    Ok(rows
        .into_iter()
        .filter_map(|row| {
            Some(JoinPair {
                project_id: row.project_id.parse().ok()?,
                user_id: row.user_id.parse().ok()?,
                when: row.when,
            })
        })
        .collect())
}

/// `user.stats.saves`: every save, by account and then project.
pub async fn saves(req: &Request) -> Result<Vec<Save>, Error> {
    let page: PageRequest<(Ulid, Ulid)> = decode_structured_message(req.message.clone())?;
    saves_page(db(), page).await
}

async fn saves_page(
    pool: &SqlitePool,
    page: PageRequest<(Ulid, Ulid)>,
) -> Result<Vec<Save>, Error> {
    let (user, project) = page
        .after
        .map(|(user, project)| (user.to_string(), project.to_string()))
        .unwrap_or_default();
    let limit = page.limit.min(MOST);

    let rows = sqlx::query!(
        r#"SELECT "user_id", "project_id", date("created") AS "day: String"
           FROM "bookmarks"
           WHERE ("user_id", "project_id") > (?, ?)
           ORDER BY "user_id", "project_id"
           LIMIT ?"#,
        user,
        project,
        limit,
    )
    .fetch_all(pool)
    .await?;

    Ok(rows
        .into_iter()
        .filter_map(|row| {
            Some(Save {
                user_id: row.user_id.parse().ok()?,
                project_id: row.project_id.parse().ok()?,
                day: row.day?,
            })
        })
        .collect())
}

/// `user.stats.project`: one project's saves, joins and answers, as they
/// stand.
pub async fn project(req: &Request) -> Result<ProjectFigures, Error> {
    let request: ProjectFiguresRequest = decode_structured_message(req.message.clone())?;
    project_figures(db(), request).await
}

/// Each of the indexed per-project reads is the project's own rows of the
/// index alone, however many projects there are. A save's day is
/// `date("created")` and a join's the day its `"when"` names, as the paged
/// feeds give them.
async fn project_figures(
    pool: &SqlitePool,
    request: ProjectFiguresRequest,
) -> Result<ProjectFigures, Error> {
    let project_id = request.project_id.to_string();
    let from_day = &request.from_day;
    let answered_from = &request.answered_from;

    let saves_total = sqlx::query_scalar!(
        r#"SELECT COUNT(*) AS "count!: i64" FROM "bookmarks" WHERE "project_id" = ?"#,
        project_id,
    )
    .fetch_one(pool)
    .await?;
    let saves_by_day = sqlx::query!(
        r#"SELECT date("created") AS "day!: String", COUNT(*) AS "count!: i64"
           FROM "bookmarks"
           WHERE "project_id" = ? AND date("created") >= ?
           GROUP BY 1"#,
        project_id,
        from_day,
    )
    .fetch_all(pool)
    .await?;

    let joins_total = sqlx::query_scalar!(
        r#"SELECT COUNT(*) AS "count!: i64" FROM "project_joins" WHERE "project_id" = ?"#,
        project_id,
    )
    .fetch_one(pool)
    .await?;
    let joins_by_day = sqlx::query!(
        r#"SELECT substr("when", 1, 10) AS "day!: String", COUNT(*) AS "count!: i64"
           FROM "project_joins"
           WHERE "project_id" = ? AND "when" >= ?
           GROUP BY 1"#,
        project_id,
        from_day,
    )
    .fetch_all(pool)
    .await?;

    // Those who said they didn't join and haven't joined since, by what
    // they said.
    let declined = sqlx::query!(
        r#"SELECT d."reason", COUNT(*) AS "count!: i64"
           FROM "project_declines" d
           WHERE d."project_id" = ?
             AND NOT EXISTS (SELECT 1 FROM "project_joins" j
                             WHERE j."user_id" = d."user_id" AND j."project_id" = d."project_id")
           GROUP BY d."reason""#,
        project_id,
    )
    .fetch_all(pool)
    .await?;
    let did_not_join = declined.iter().map(|row| row.count).sum();
    let by_reason: HashMap<Reason, i64> = declined
        .iter()
        .filter_map(|row| Some((Reason::of(&row.reason)?, row.count)))
        .collect();

    let answered_since = sqlx::query_scalar!(
        r#"SELECT "user_id" AS "user_id!: String" FROM "project_joins"
           WHERE "project_id" = ?1 AND "when" >= ?2
           UNION
           SELECT "user_id" FROM "project_declines"
           WHERE "project_id" = ?1 AND "when" >= ?2"#,
        project_id,
        answered_from,
    )
    .fetch_all(pool)
    .await?;

    let visitors = serde_json::to_string(&request.visitors)?;
    let answered = sqlx::query_scalar!(
        r#"SELECT "user_id" AS "user_id!: String" FROM "project_joins"
           WHERE "project_id" = ?1 AND "user_id" IN (SELECT "value" FROM json_each(?2))
           UNION
           SELECT "user_id" FROM "project_declines"
           WHERE "project_id" = ?1 AND "user_id" IN (SELECT "value" FROM json_each(?2))"#,
        project_id,
        visitors,
    )
    .fetch_all(pool)
    .await?;

    let ids =
        |ids: Vec<String>| -> Vec<Ulid> { ids.iter().filter_map(|id| id.parse().ok()).collect() };

    Ok(ProjectFigures {
        saves: DayTally {
            total: saves_total,
            by_day: saves_by_day
                .into_iter()
                .map(|row| (row.day, row.count))
                .collect(),
        },
        joins: DayTally {
            total: joins_total,
            by_day: joins_by_day
                .into_iter()
                .map(|row| (row.day, row.count))
                .collect(),
        },
        did_not_join,
        reasons: Reason::ALL
            .into_iter()
            .map(|reason| (reason, by_reason.get(&reason).copied().unwrap_or(0)))
            .collect(),
        answered_since: ids(answered_since),
        answered: ids(answered),
    })
}

/// `user.stats.people`: the accounts a project's audience can say something
/// about, by account.
pub async fn people(req: &Request) -> Result<Vec<Person>, Error> {
    let page: PageRequest<Ulid> = decode_structured_message(req.message.clone())?;
    people_page(db(), page).await
}

async fn people_page(pool: &SqlitePool, page: PageRequest<Ulid>) -> Result<Vec<Person>, Error> {
    let after = page.after.map(|user| user.to_string()).unwrap_or_default();
    let limit = page.limit.min(MOST);

    let rows = sqlx::query!(
        r#"SELECT "user_id", "gender", "birthday",
                  ("is_staff" OR "is_superuser") AS "is_staff!: bool"
           FROM "users"
           WHERE "user_id" > ?
             AND (COALESCE("gender", '') <> ''
                  OR COALESCE("birthday", '') <> ''
                  OR "is_staff" OR "is_superuser")
           ORDER BY "user_id"
           LIMIT ?"#,
        after,
        limit,
    )
    .fetch_all(pool)
    .await?;

    Ok(rows
        .into_iter()
        .filter_map(|row| {
            Some(Person {
                user_id: row.user_id.parse().ok()?,
                gender: Gender::from_profile(row.gender.as_deref()),
                birthday: row.birthday.filter(|birthday| !birthday.trim().is_empty()),
                is_staff: row.is_staff,
            })
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use assert2::check;

    const ADA: &str = "01HQ3Z8Y6V2N4J5K7M8P9R0S1A";
    const BEA: &str = "01HQ3Z8Y6V2N4J5K7M8P9R0S1B";
    const CY: &str = "01HQ3Z8Y6V2N4J5K7M8P9R0S1C";
    const PROJECT: &str = "01HQ3Z8Y6V2N4J5K7M8P9R0P01";
    const OTHER: &str = "01HQ3Z8Y6V2N4J5K7M8P9R0P02";

    async fn pool() -> SqlitePool {
        let pool = SqlitePool::connect("sqlite::memory:").await.unwrap();

        for statement in [
            r#"CREATE TABLE "users" ("user_id" TEXT PRIMARY KEY, "gender" TEXT,
                   "birthday" TEXT, "is_staff" INTEGER NOT NULL DEFAULT 0,
                   "is_superuser" INTEGER NOT NULL DEFAULT 0)"#,
            r#"CREATE TABLE "project_joins" ("user_id" TEXT NOT NULL,
                   "project_id" TEXT NOT NULL, "when" TEXT NOT NULL,
                   PRIMARY KEY ("user_id", "project_id"))"#,
            r#"CREATE TABLE "bookmarks" ("user_id" TEXT NOT NULL,
                   "project_id" TEXT NOT NULL, "created" TEXT NOT NULL,
                   "starred" BOOLEAN NOT NULL DEFAULT 1)"#,
            r#"CREATE TABLE "project_declines" ("user_id" TEXT NOT NULL,
                   "project_id" TEXT NOT NULL, "when" TEXT NOT NULL,
                   "reason" TEXT NOT NULL,
                   PRIMARY KEY ("user_id", "project_id"))"#,
        ] {
            sqlx::query(statement).execute(&pool).await.unwrap();
        }

        pool
    }

    #[tokio::test]
    async fn joins_page_through_in_order() {
        let pool = pool().await;
        for (user, project) in [(ADA, PROJECT), (BEA, PROJECT), (CY, OTHER)] {
            sqlx::query(r#"INSERT INTO "project_joins" VALUES (?, ?, '2026-01-01T00:00:00Z')"#)
                .bind(user)
                .bind(project)
                .execute(&pool)
                .await
                .unwrap();
        }

        let first = joins_page(&pool, PageRequest::first(2)).await.unwrap();
        check!(first.len() == 2);

        let last = first.last().unwrap();
        let rest = joins_page(
            &pool,
            PageRequest {
                after: Some((last.user_id, last.project_id)),
                limit: 2,
            },
        )
        .await
        .unwrap();

        check!(rest.len() == 1);
        check!(rest[0].user_id.to_string() == CY);
    }

    #[tokio::test]
    async fn every_save_comes_with_its_day() {
        let pool = pool().await;
        for (user, created, starred) in [
            (ADA, "2026-11-01T10:00:00Z", true),
            (BEA, "2026-11-01 23:00:00", true),
            (CY, "2026-11-02T01:00:00Z", false),
        ] {
            sqlx::query(r#"INSERT INTO "bookmarks" VALUES (?, ?, ?, ?)"#)
                .bind(user)
                .bind(PROJECT)
                .bind(created)
                .bind(starred)
                .execute(&pool)
                .await
                .unwrap();
        }

        let saves = saves_page(&pool, PageRequest::first(10)).await.unwrap();

        check!(saves.len() == 3);
        check!(saves[0].day == "2026-11-01");
        check!(saves[1].day == "2026-11-01");
        check!(saves[2].day == "2026-11-02");
    }

    #[tokio::test]
    async fn a_projects_figures_are_read_as_they_stand() {
        const DEE: &str = "01HQ3Z8Y6V2N4J5K7M8P9R0S1D";
        const EVE: &str = "01HQ3Z8Y6V2N4J5K7M8P9R0S1E";
        let pool = pool().await;

        for (user, project, created) in [
            (ADA, PROJECT, "2026-01-01 10:00:00"),
            (BEA, PROJECT, "2026-11-17T08:00:00Z"),
            (CY, OTHER, "2026-11-17T08:00:00Z"),
        ] {
            sqlx::query(r#"INSERT INTO "bookmarks" VALUES (?, ?, ?, 1)"#)
                .bind(user)
                .bind(project)
                .bind(created)
                .execute(&pool)
                .await
                .unwrap();
        }
        for (user, when) in [(ADA, "2025-05-01T00:00:00Z"), (BEA, "2026-11-17T09:00:00Z")] {
            sqlx::query(r#"INSERT INTO "project_joins" VALUES (?, ?, ?)"#)
                .bind(user)
                .bind(PROJECT)
                .bind(when)
                .execute(&pool)
                .await
                .unwrap();
        }
        // Ada said she didn't join, and then joined; Cy didn't, for a
        // reason offered, today; Dee didn't, in her own words, long ago.
        for (user, when, reason) in [
            (ADA, "2025-04-01T00:00:00Z", "timing"),
            (CY, "2026-11-17T10:00:00Z", "timing"),
            (DEE, "2025-04-01T00:00:00Z", "Too far"),
        ] {
            sqlx::query(r#"INSERT INTO "project_declines" VALUES (?, ?, ?, ?)"#)
                .bind(user)
                .bind(PROJECT)
                .bind(when)
                .bind(reason)
                .execute(&pool)
                .await
                .unwrap();
        }

        let figures = project_figures(
            &pool,
            ProjectFiguresRequest {
                project_id: PROJECT.parse().unwrap(),
                from_day: String::from("2026-08-20"),
                answered_from: String::from("2026-11-17"),
                visitors: vec![CY.parse().unwrap(), EVE.parse().unwrap()],
            },
        )
        .await
        .unwrap();

        check!(figures.saves.total == 2);
        check!(figures.saves.by_day == [(String::from("2026-11-17"), 1)]);
        check!(figures.joins.total == 2);
        check!(figures.joins.by_day == [(String::from("2026-11-17"), 1)]);
        check!(figures.did_not_join == 2);
        check!(figures.reasons.len() == Reason::ALL.len());
        check!(figures.reasons.contains(&(Reason::Timing, 1)));
        let mut answered_since: Vec<String> =
            figures.answered_since.iter().map(Ulid::to_string).collect();
        answered_since.sort();
        check!(answered_since == [BEA, CY]);
        check!(figures.answered == [CY.parse::<Ulid>().unwrap()]);
    }

    #[tokio::test]
    async fn people_are_those_with_something_to_say() {
        let pool = pool().await;
        for (user, gender, birthday, staff) in [
            (ADA, "Female", "", false),
            (BEA, "", "", false),
            (CY, "", "", true),
        ] {
            sqlx::query(r#"INSERT INTO "users" VALUES (?, ?, ?, ?, 0)"#)
                .bind(user)
                .bind(gender)
                .bind(birthday)
                .bind(staff)
                .execute(&pool)
                .await
                .unwrap();
        }

        let people = people_page(&pool, PageRequest::first(10)).await.unwrap();

        check!(people.len() == 2);
        check!(people[0].gender == Gender::Female);
        check!(people[0].birthday == None);
        check!(people[1].is_staff);
    }
}
