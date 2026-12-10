//! Who went to a project's site and said they didn't join it, and why: the
//! answers to the dashboard's "Did you join?", and orrery's copies of its
//! own (`Join.kind` 2, "did not participate", and its `reason`). The table's
//! migration gives the rules between these and joins.

use anyhow::Error;
use async_nats::service::Request;
use common::{
    message::{
        project_stats::{Decline, PageRequest, WrittenReason, WrittenReasonsRequest},
        user::ProjectDeclineRequest,
    },
    service::decode_structured_message,
    shared::db,
    timestring::TimeString,
    transaction::Immediate,
};
use sqlx::SqlitePool;
use ulid::Ulid;

/// The most rows a page of a feed holds, so that it fits in one NATS
/// message.
const MOST: u32 = 5_000;

/// The most written reasons listed.
const MOST_WRITTEN: u32 = 100;

/// The longest reason kept, in characters: a few sentences.
const LONGEST_REASON: usize = 2_000;

/// `user.declines.create`: someone's word, given here, that they didn't
/// join a project they went to.
pub async fn create(req: &Request) -> Result<(), Error> {
    let message: ProjectDeclineRequest = decode_structured_message(req.message.clone())?;
    store_decline(
        db(),
        &message.user_id.to_string(),
        &message.project_id.to_string(),
        &TimeString::now(),
        &message.reason,
    )
    .await
}

/// `user.declines.by_user`: the projects someone has said they didn't join.
pub async fn by_user(req: &Request) -> Result<Vec<Ulid>, Error> {
    let user_id: Ulid = decode_structured_message(req.message.clone())?;
    let user_id = user_id.to_string();
    let rows = sqlx::query_scalar!(
        r#"SELECT "project_id" FROM "project_declines" WHERE "user_id" = ?"#,
        user_id,
    )
    .fetch_all(db())
    .await?;
    Ok(rows.into_iter().filter_map(|id| id.parse().ok()).collect())
}

/// A reason as it's kept: trimmed, and no longer than [`LONGEST_REASON`].
fn kept(reason: &str) -> String {
    reason.trim().chars().take(LONGEST_REASON).collect()
}

/// Record, as given here, that `user_id` didn't join `project_id`, saying
/// so at `when`, for `reason`. It replaces any earlier word of theirs.
pub(crate) async fn store_decline(
    pool: &SqlitePool,
    user_id: &str,
    project_id: &str,
    when: &TimeString,
    reason: &str,
) -> Result<(), Error> {
    let reason = kept(reason);
    sqlx::query!(
        r#"INSERT INTO "project_declines" ("user_id", "project_id", "when", "reason", "source")
           VALUES (?, ?, ?, ?, 'explicit')
           ON CONFLICT ("user_id", "project_id") DO UPDATE SET
               "when" = excluded."when", "reason" = excluded."reason",
               "source" = excluded."source""#,
        user_id,
        project_id,
        when,
        reason,
    )
    .execute(pool)
    .await?;
    Ok(())
}

/// Record orrery's copy of `user_id`'s word that they didn't join
/// `project_id`, made at `when`, for `reason`, in place of orrery's copy of
/// a join; an answer given here stands.
pub(crate) async fn store_legacy_decline(
    pool: &SqlitePool,
    user_id: &str,
    project_id: &str,
    when: &TimeString,
    reason: &str,
) -> Result<(), Error> {
    let reason = kept(reason);
    let mut tx = Immediate::begin_with_retry(pool, None, None).await?;
    sqlx::query!(
        r#"DELETE FROM "project_joins"
           WHERE "user_id" = ? AND "project_id" = ? AND "source" = 'legacy_orrery'"#,
        user_id,
        project_id,
    )
    .execute(&mut tx)
    .await?;
    sqlx::query!(
        r#"INSERT INTO "project_declines" ("user_id", "project_id", "when", "reason", "source")
           VALUES (?, ?, ?, ?, 'legacy_orrery')
           ON CONFLICT ("user_id", "project_id") DO UPDATE SET
               "when" = excluded."when", "reason" = excluded."reason"
           WHERE "source" = 'legacy_orrery'"#,
        user_id,
        project_id,
        when,
        reason,
    )
    .execute(&mut tx)
    .await?;
    tx.commit().await?;
    Ok(())
}

/// Remove orrery's copy of `user_id`'s word that they didn't join
/// `project_id`, now that orrery no longer records it, leaving any given
/// here.
pub(crate) async fn retract_legacy_decline(
    pool: &SqlitePool,
    user_id: &str,
    project_id: &str,
) -> Result<(), Error> {
    sqlx::query!(
        r#"DELETE FROM "project_declines"
           WHERE "user_id" = ? AND "project_id" = ? AND "source" = 'legacy_orrery'"#,
        user_id,
        project_id,
    )
    .execute(pool)
    .await?;
    Ok(())
}

/// `user.stats.declines`: every decline, by account and then project.
pub async fn declines(req: &Request) -> Result<Vec<Decline>, Error> {
    let page: PageRequest<(Ulid, Ulid)> = decode_structured_message(req.message.clone())?;
    declines_page(db(), page).await
}

async fn declines_page(
    pool: &SqlitePool,
    page: PageRequest<(Ulid, Ulid)>,
) -> Result<Vec<Decline>, Error> {
    let (user, project) = page
        .after
        .map(|(user, project)| (user.to_string(), project.to_string()))
        .unwrap_or_default();
    let limit = page.limit.min(MOST);

    let rows = sqlx::query!(
        r#"SELECT "user_id", "project_id"
           FROM "project_declines"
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
            Some(Decline {
                user_id: row.user_id.parse().ok()?,
                project_id: row.project_id.parse().ok()?,
            })
        })
        .collect())
}

/// `user.stats.written_reasons`: the latest reasons for not joining a
/// project given in someone's own words, newest first.
pub async fn written_reasons(req: &Request) -> Result<Vec<WrittenReason>, Error> {
    let request: WrittenReasonsRequest = decode_structured_message(req.message.clone())?;
    written_reasons_of(db(), request).await
}

async fn written_reasons_of(
    pool: &SqlitePool,
    request: WrittenReasonsRequest,
) -> Result<Vec<WrittenReason>, Error> {
    let project_id = request.project_id.to_string();
    let codes: Vec<&str> = common::message::project_stats::Reason::ALL
        .into_iter()
        .map(|reason| reason.code())
        .collect();
    let codes = serde_json::to_string(&codes)?;
    let limit = request.limit.min(MOST_WRITTEN);

    let rows = sqlx::query!(
        r#"SELECT "user_id", "when", "reason"
           FROM "project_declines"
           WHERE "project_id" = ? AND "reason" <> ''
             AND "reason" NOT IN (SELECT "value" FROM json_each(?))
           ORDER BY unixepoch("when", 'subsec') DESC
           LIMIT ?"#,
        project_id,
        codes,
        limit,
    )
    .fetch_all(pool)
    .await?;

    Ok(rows
        .into_iter()
        .filter_map(|row| {
            Some(WrittenReason {
                user_id: row.user_id.parse().ok()?,
                when: row.when,
                reason: row.reason,
            })
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use assert2::check;
    use common::message::user::JoinSource;

    use super::*;
    use crate::project_joins::store_join;

    const ADA: &str = "01JADA0000000000000000000A";
    const BEA: &str = "01JBEA0000000000000000000B";
    const CY: &str = "01JCY00000000000000000000C";
    const SQUIRREL: &str = "01JSQRR0000000000000000000";

    async fn fixture() -> SqlitePool {
        let pool = sqlx::sqlite::SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .unwrap();
        sqlx::raw_sql(
            r#"create table "users" ("user_id" text primary key not null);
               create table "misc" ("key" text primary key not null, "value");"#,
        )
        .execute(&pool)
        .await
        .unwrap();
        for migration in [
            include_str!("../migrations/20251112172628_project_joins.up.sql"),
            include_str!("../migrations/20261111123511_project_join_when_and_source.up.sql"),
            include_str!("../migrations/20261207170909_project_declines.up.sql"),
        ] {
            sqlx::raw_sql(migration).execute(&pool).await.unwrap();
        }
        for user_id in [ADA, BEA, CY] {
            sqlx::query(r#"insert into "users" ("user_id") values (?)"#)
                .bind(user_id)
                .execute(&pool)
                .await
                .unwrap();
        }
        pool
    }

    fn at(when: &str) -> TimeString {
        TimeString::try_from(when.to_string()).unwrap()
    }

    async fn decline(pool: &SqlitePool, user_id: &str) -> Option<(String, String)> {
        sqlx::query_as(
            r#"select "reason", "source" from "project_declines"
               where "user_id" = ? and "project_id" = ?"#,
        )
        .bind(user_id)
        .bind(SQUIRREL)
        .fetch_optional(pool)
        .await
        .unwrap()
    }

    async fn joined(pool: &SqlitePool, user_id: &str) -> bool {
        sqlx::query_scalar::<_, i64>(
            r#"select count(*) from "project_joins" where "user_id" = ? and "project_id" = ?"#,
        )
        .bind(user_id)
        .bind(SQUIRREL)
        .fetch_one(pool)
        .await
        .unwrap()
            > 0
    }

    #[tokio::test]
    async fn orrerys_decline_replaces_its_join_and_its_join_its_decline() {
        let pool = fixture().await;
        let when = at("2020-01-01T00:00:00Z");
        store_join(&pool, ADA, SQUIRREL, &when, JoinSource::LegacyOrrery)
            .await
            .unwrap();

        store_legacy_decline(&pool, ADA, SQUIRREL, &when, "timing")
            .await
            .unwrap();
        check!(!joined(&pool, ADA).await);
        check!(decline(&pool, ADA).await == Some(("timing".into(), "legacy_orrery".into())));

        store_join(&pool, ADA, SQUIRREL, &when, JoinSource::LegacyOrrery)
            .await
            .unwrap();
        check!(joined(&pool, ADA).await);
        check!(decline(&pool, ADA).await == None);
    }

    #[tokio::test]
    async fn an_answer_given_here_outlasts_orrerys_copy_but_not_a_join() {
        let pool = fixture().await;
        let when = at("2027-01-01T00:00:00Z");
        store_decline(&pool, ADA, SQUIRREL, &when, "  The app wouldn't install ")
            .await
            .unwrap();

        store_legacy_decline(&pool, ADA, SQUIRREL, &when, "timing")
            .await
            .unwrap();
        retract_legacy_decline(&pool, ADA, SQUIRREL).await.unwrap();
        check!(
            decline(&pool, ADA).await
                == Some(("The app wouldn't install".into(), "explicit".into()))
        );

        // Orrery's join leaves it; one recorded here replaces it.
        store_join(&pool, ADA, SQUIRREL, &when, JoinSource::LegacyOrrery)
            .await
            .unwrap();
        check!(decline(&pool, ADA).await.is_some());
        store_join(&pool, ADA, SQUIRREL, &when, JoinSource::Explicit)
            .await
            .unwrap();
        check!(decline(&pool, ADA).await == None);
    }

    #[tokio::test]
    async fn written_reasons_are_the_ones_not_offered_newest_first() {
        let pool = fixture().await;
        store_decline(
            &pool,
            ADA,
            SQUIRREL,
            &at("2027-01-01T00:00:00Z"),
            "Too far away",
        )
        .await
        .unwrap();
        store_decline(&pool, BEA, SQUIRREL, &at("2027-02-01T00:00:00Z"), "timing")
            .await
            .unwrap();
        // Orrery's copies are kept trimmed too, so one of nothing but
        // whitespace isn't listed.
        store_legacy_decline(&pool, CY, SQUIRREL, &at("2027-03-01T00:00:00Z"), " \n\t ")
            .await
            .unwrap();

        let written = written_reasons_of(
            &pool,
            WrittenReasonsRequest {
                project_id: SQUIRREL.parse().unwrap(),
                limit: 10,
            },
        )
        .await
        .unwrap();
        check!(written.len() == 1);
        check!(written[0].reason == "Too far away");

        let all = declines_page(&pool, PageRequest::first(10)).await.unwrap();
        check!(all.len() == 3);
        check!(all[0].user_id.to_string() == ADA);
    }
}
