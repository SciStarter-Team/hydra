//! NASA's Solar System Ambassadors roster, and how far the accounts on it
//! have got through SciStarter's trainings (`user.ssa.progress`), for the
//! report in `common::ssa_progress`.
//!
//! Until cutover, staff keep the roster in orrery's admin, and the roster
//! sync copies it here, keyed on orrery's row id.
//!
//! An account is on the roster when any address it owns (`emails`, which
//! holds orrery's username, email and additional_email alike) is a roster
//! address, case aside. The `solar-system-ambassador` tag is not consulted:
//! it is applied at signup, so it misses anyone NASA added to the roster
//! after they had joined SciStarter.

use anyhow::Error;
use async_nats::service::Request;
use common::{
    badge::Badge,
    message::dashboard::{SsaAccount, SsaProgressResponse},
    shared::db,
    transaction::Immediate,
};
use serde::Deserialize;
use sqlx::SqlitePool;

/// A roster row as orrery's `/staff/sync/solar_system_ambassadors` gives it.
#[derive(Debug, Clone, Deserialize)]
pub struct OrreryRosterEntry {
    pub id: i64,
    pub email: String,
}

/// The one form a roster address is stored and matched in.
fn normalize(address: &str) -> String {
    address.trim().to_lowercase()
}

pub async fn mirror_orrery(entries: &[OrreryRosterEntry]) -> Result<(), Error> {
    mirror(db(), entries).await
}

/// Make the roster rows copied from orrery match `entries`, the whole of
/// orrery's roster, in one transaction: each is added or brought up to date,
/// and a copy whose original is gone is deleted. Rows made here are left
/// alone.
async fn mirror(pool: &SqlitePool, entries: &[OrreryRosterEntry]) -> Result<(), Error> {
    let mut tx = Immediate::begin_with_retry(pool, None, None).await?;

    for entry in entries {
        let email = normalize(&entry.email);

        sqlx::query!(
            r#"INSERT INTO "solar_system_ambassadors" ("email", "orrery_id")
               VALUES (?, ?)
               ON CONFLICT ("orrery_id") DO UPDATE SET "email" = excluded."email""#,
            email,
            entry.id,
        )
        .execute(&mut tx)
        .await?;
    }

    let kept = serde_json::to_string(&entries.iter().map(|entry| entry.id).collect::<Vec<_>>())?;

    sqlx::query!(
        r#"DELETE FROM "solar_system_ambassadors"
           WHERE "orrery_id" IS NOT NULL
             AND "orrery_id" NOT IN (SELECT "value" FROM json_each(?))"#,
        kept,
    )
    .execute(&mut tx)
    .await?;

    tx.commit().await?;
    Ok(())
}

pub async fn progress(_req: &Request) -> Result<SsaProgressResponse, Error> {
    read_progress(db()).await
}

/// The roster's size, and every account whose address is on it with the
/// milestones it has reached.
///
/// Finishing the Foundations module is `hour1_completed_at`, orrery's
/// `foundationsstate <> 'initial'`. Being an Ambassador is membership of
/// `ambassador_directory_members`, the one definition the directory, the
/// profile and the map read too.
async fn read_progress(pool: &SqlitePool) -> Result<SsaProgressResponse, Error> {
    let roster_size = sqlx::query_scalar!(
        r#"SELECT count(DISTINCT "email") AS "count!: i64"
           FROM "solar_system_ambassadors"
           WHERE "email" <> ''"#
    )
    .fetch_one(pool)
    .await?;

    let foundations_badge = Badge::FoundationsOfCitizenScience.badgeclass();

    let accounts = sqlx::query_as!(
        SsaAccount,
        r#"WITH "roster" AS (
               SELECT DISTINCT "email" AS "address"
               FROM "solar_system_ambassadors"
               WHERE "email" <> ''
           ),
           "matched" AS (
               SELECT DISTINCT r."address", e."user_id"
               FROM "emails" e
               JOIN "roster" r ON lower(trim(e."email")) = r."address"
           )
           SELECT m."address" AS "address!",
                  EXISTS (SELECT 1 FROM "foundations_progress" f
                          WHERE f."user_id" = m."user_id"
                            AND f."hour1_completed_at" IS NOT NULL)
                      AS "foundations_training!: bool",
                  EXISTS (SELECT 1 FROM "user_badges" b
                          WHERE b."user_id" = m."user_id" AND b."badgeclass" = ?)
                      AS "foundations_badge!: bool",
                  EXISTS (SELECT 1 FROM "certificates" c
                          WHERE c."user_id" = m."user_id" AND c."mode" = 'champion')
                      AS "champion_certificate!: bool",
                  EXISTS (SELECT 1 FROM "ambassador_directory_members" a
                          WHERE a."user_id" = m."user_id")
                      AS "ambassador!: bool"
           FROM "matched" m
           ORDER BY m."address""#,
        foundations_badge,
    )
    .fetch_all(pool)
    .await?;

    Ok(SsaProgressResponse {
        roster_size: u64::try_from(roster_size).unwrap_or_default(),
        accounts,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use assert2::check;

    const ADA: &str = "01HQ3Z8Y6V2N4J5K7M8P9R0S1A";
    const BEA: &str = "01HQ3Z8Y6V2N4J5K7M8P9R0S1B";
    const CY: &str = "01HQ3Z8Y6V2N4J5K7M8P9R0S1C";

    /// The roster's own table, and stand-ins for the tables and the view the
    /// progress query reads, holding only the columns it reads.
    async fn pool() -> SqlitePool {
        let pool = sqlx::sqlite::SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .expect("pool");

        sqlx::raw_sql(include_str!(
            "../migrations/20261201163643_solar_system_ambassadors.up.sql"
        ))
        .execute(&pool)
        .await
        .expect("schema");

        for statement in [
            r#"CREATE TABLE "emails" ("user_id" TEXT NOT NULL, "email" TEXT NOT NULL)"#,
            r#"CREATE TABLE "foundations_progress" ("user_id" TEXT PRIMARY KEY,
                   "hour1_completed_at" TEXT)"#,
            r#"CREATE TABLE "user_badges" ("user_id" TEXT NOT NULL, "badgeclass" TEXT NOT NULL)"#,
            r#"CREATE TABLE "certificates" ("user_id" TEXT NOT NULL, "mode" TEXT NOT NULL)"#,
            r#"CREATE TABLE "ambassador_directory_members" ("user_id" TEXT NOT NULL)"#,
        ] {
            sqlx::query(statement).execute(&pool).await.expect("schema");
        }

        pool
    }

    fn orrery(id: i64, email: &str) -> OrreryRosterEntry {
        OrreryRosterEntry {
            id,
            email: email.to_string(),
        }
    }

    async fn roster(pool: &SqlitePool) -> Vec<(String, Option<i64>)> {
        sqlx::query_as(
            r#"SELECT "email", "orrery_id" FROM "solar_system_ambassadors" ORDER BY "email""#,
        )
        .fetch_all(pool)
        .await
        .unwrap()
    }

    async fn run(pool: &SqlitePool, statement: &'static str, binds: &[&str]) {
        let mut query = sqlx::query(statement);

        for bind in binds {
            query = query.bind(bind.to_string());
        }

        query.execute(pool).await.unwrap();
    }

    #[tokio::test]
    async fn the_mirror_follows_orrery_and_keeps_rows_made_here() {
        let pool = pool().await;

        run(
            &pool,
            r#"INSERT INTO "solar_system_ambassadors" ("email") VALUES ('local@example.invalid')"#,
            &[],
        )
        .await;

        mirror(
            &pool,
            &[
                orrery(1, " A@Example.Invalid "),
                orrery(2, "b@example.invalid"),
            ],
        )
        .await
        .unwrap();

        check!(
            roster(&pool).await
                == [
                    ("a@example.invalid".to_string(), Some(1)),
                    ("b@example.invalid".to_string(), Some(2)),
                    ("local@example.invalid".to_string(), None),
                ]
        );

        mirror(&pool, &[orrery(2, "c@example.invalid")])
            .await
            .unwrap();

        check!(
            roster(&pool).await
                == [
                    ("c@example.invalid".to_string(), Some(2)),
                    ("local@example.invalid".to_string(), None),
                ]
        );
    }

    #[tokio::test]
    async fn accounts_match_on_any_address_and_report_their_milestones() {
        let pool = pool().await;

        mirror(
            &pool,
            &[
                orrery(1, "ada@example.invalid"),
                orrery(2, "bea@example.invalid"),
                orrery(3, "bea@example.invalid"),
                orrery(4, "nobody@example.invalid"),
                orrery(5, ""),
            ],
        )
        .await
        .unwrap();

        // Ada matches on her second address, in another case; Bea on her
        // only one; Cy is not on the roster.
        for (user, email) in [
            (ADA, "ada.primary@example.invalid"),
            (ADA, "Ada@Example.Invalid"),
            (BEA, "bea@example.invalid"),
            (CY, "cy@example.invalid"),
        ] {
            run(
                &pool,
                r#"INSERT INTO "emails" VALUES (?, ?)"#,
                &[user, email],
            )
            .await;
        }

        let badge = Badge::FoundationsOfCitizenScience.badgeclass();

        for (statement, binds) in [
            (
                r#"INSERT INTO "foundations_progress" VALUES (?, '2026-01-01T00:00:00Z')"#,
                vec![ADA],
            ),
            (
                r#"INSERT INTO "foundations_progress" VALUES (?, NULL)"#,
                vec![BEA],
            ),
            (
                r#"INSERT INTO "user_badges" VALUES (?, ?)"#,
                vec![ADA, badge],
            ),
            (
                r#"INSERT INTO "user_badges" VALUES (?, 'another-badge')"#,
                vec![BEA],
            ),
            (
                r#"INSERT INTO "certificates" VALUES (?, 'champion')"#,
                vec![BEA],
            ),
            (
                r#"INSERT INTO "certificates" VALUES (?, 'other')"#,
                vec![ADA],
            ),
            (
                r#"INSERT INTO "ambassador_directory_members" VALUES (?)"#,
                vec![CY],
            ),
        ] {
            run(&pool, statement, &binds).await;
        }

        let response = read_progress(&pool).await.unwrap();

        check!(response.roster_size == 3);
        check!(
            response.accounts
                == [
                    SsaAccount {
                        address: "ada@example.invalid".to_string(),
                        foundations_training: true,
                        foundations_badge: true,
                        champion_certificate: false,
                        ambassador: false,
                    },
                    SsaAccount {
                        address: "bea@example.invalid".to_string(),
                        foundations_training: false,
                        foundations_badge: false,
                        champion_certificate: true,
                        ambassador: false,
                    },
                ]
        );
    }
}
