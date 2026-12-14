//! NASA's Solar System Ambassadors rosters, and when the accounts on them
//! reached each step through SciStarter's trainings (`user.ssa.history`),
//! for the report in `common::ssa_progress`.
//!
//! NASA sends its complete list from time to time, and each is kept as a
//! roster dated by the day it describes. Until cutover, staff load them in
//! orrery, and the roster sync copies them here, keyed on orrery's roster id.
//! Once hydra keeps the copies, staff load them here (`user.ssa.load_roster`).
//!
//! An account is on a roster when any address it holds is a roster address,
//! case aside: one in `emails`, which holds orrery's username, email and
//! additional_email alike, or its `primary_email`. `emails` gives an address
//! to one account only, so where two of orrery's accounts named the same
//! address, the second keeps it only as its primary address (orrery's
//! `email`); matching on that too finds it as orrery does. The `solar-system-ambassador` tag is not consulted:
//! it is applied at signup, so it misses anyone NASA added to the roster
//! after they had joined SciStarter.
//!
//! **Dating.** Every milestone is dated by evidence that is written once:
//! the account by `date_joined`; the Foundations training by
//! [`crate::foundations::completion`], the rule the monthly Foundations
//! report uses; the Foundations badge and the Champion certificate by their
//! first grant; and being an Ambassador by `users.ambassador`, written when
//! they became one and kept by a returning Ambassador. An Ambassador is a
//! member of `ambassador_directory_members`, the one definition the
//! directory, the profile and the map read too. The Ambassador badge is not
//! evidence of it: it is granted at acceptance, about a month earlier.

use anyhow::{Error, anyhow};
use async_nats::service::Request;
use common::{
    badge::Badge,
    message::dashboard::{SsaAccount, SsaHistoryResponse, SsaRoster, SsaRosterLoad},
    primary::CopyKeeper,
    report_kit::day::Day,
    service::decode_structured_message,
    shared::db,
    ssa_progress::report::normalize,
    timestring::TimeString,
    transaction::Immediate,
};
use serde::Deserialize;
use sqlx::SqlitePool;

use crate::foundations::completion;

/// A roster as orrery's `/staff/sync/solar_system_ambassador_rosters` gives
/// it. The feed lists them in the order orrery loaded them.
#[derive(Debug, Clone, Deserialize)]
pub struct OrreryRoster {
    pub id: i64,
    /// `YYYY-MM-DD`.
    pub as_of: String,
    /// RFC 3339, UTC.
    pub uploaded: String,
    pub emails: Vec<String>,
}

/// A roster's addresses in the one form they are stored and matched in,
/// each once, as a JSON array for `json_each`.
fn addresses_json(addresses: &[String]) -> Result<String, Error> {
    let mut addresses: Vec<String> = addresses
        .iter()
        .map(|address| normalize(address))
        .filter(|address| !address.is_empty())
        .collect();
    addresses.sort();
    addresses.dedup();

    Ok(serde_json::to_string(&addresses)?)
}

pub async fn mirror_orrery(rosters: &[OrreryRoster]) -> Result<(), Error> {
    mirror(db(), rosters).await
}

/// Make the rosters copied from orrery match `rosters`, every roster orrery
/// has, in one transaction: each is added or brought up to date, and a copy
/// whose original is gone is deleted. A new roster is added after every
/// roster already here, in the feed's order, which is the order orrery
/// loaded them. Rosters loaded here are left alone.
async fn mirror(pool: &SqlitePool, rosters: &[OrreryRoster]) -> Result<(), Error> {
    let mut tx = Immediate::begin_with_retry(pool, None, None).await?;

    for roster in rosters {
        if Day::parse(&roster.as_of).is_none() {
            return Err(anyhow!(
                "orrery's roster {} is dated {:?}, which is not a day",
                roster.id,
                roster.as_of
            ));
        }

        let roster_id = sqlx::query_scalar!(
            r#"INSERT INTO "solar_system_ambassador_rosters" ("orrery_id", "as_of", "uploaded")
               VALUES (?, ?, ?)
               ON CONFLICT ("orrery_id") DO UPDATE SET
                   "as_of" = excluded."as_of",
                   "uploaded" = excluded."uploaded"
               RETURNING "roster_id""#,
            roster.id,
            roster.as_of,
            roster.uploaded,
        )
        .fetch_one(&mut tx)
        .await?;

        let addresses = addresses_json(&roster.emails)?;

        sqlx::query!(
            r#"DELETE FROM "solar_system_ambassador_roster_addresses"
               WHERE "roster_id" = ?
                 AND "email" NOT IN (SELECT "value" FROM json_each(?))"#,
            roster_id,
            addresses,
        )
        .execute(&mut tx)
        .await?;

        sqlx::query!(
            r#"INSERT INTO "solar_system_ambassador_roster_addresses" ("roster_id", "email")
               SELECT ?, "value" FROM json_each(?)
               WHERE true
               ON CONFLICT DO NOTHING"#,
            roster_id,
            addresses,
        )
        .execute(&mut tx)
        .await?;
    }

    let kept = serde_json::to_string(&rosters.iter().map(|roster| roster.id).collect::<Vec<_>>())?;

    sqlx::query!(
        r#"DELETE FROM "solar_system_ambassador_rosters"
           WHERE "orrery_id" IS NOT NULL
             AND "orrery_id" NOT IN (SELECT "value" FROM json_each(?))"#,
        kept,
    )
    .execute(&mut tx)
    .await?;

    tx.commit().await?;
    Ok(())
}

/// `user.ssa.load_roster`: keep a roster staff loaded here. Refused while
/// orrery keeps the roster, since the copy of orrery's is the only one then.
pub async fn load_roster(req: &Request) -> Result<(), Error> {
    let roster: SsaRosterLoad = decode_structured_message(req.message.clone())?;

    if CopyKeeper::now().orrery_keeps_copies() {
        return Err(anyhow!(
            "Rosters are loaded in orrery until hydra keeps the roster"
        ));
    }

    load(db(), &roster, TimeString::now()).await
}

async fn load(pool: &SqlitePool, load: &SsaRosterLoad, now: TimeString) -> Result<(), Error> {
    let as_of = Day::parse(&load.as_of)
        .ok_or_else(|| anyhow!("{:?} is not a day", load.as_of))?
        .to_string();
    let addresses = addresses_json(&load.addresses)?;
    let uploaded_by = load.uploaded_by.to_string();

    let mut tx = Immediate::begin_with_retry(pool, None, None).await?;

    let roster_id = sqlx::query_scalar!(
        r#"INSERT INTO "solar_system_ambassador_rosters"
               ("as_of", "uploaded", "uploaded_by", "source")
           VALUES (?, ?, ?, ?)
           RETURNING "roster_id""#,
        as_of,
        now,
        uploaded_by,
        load.source,
    )
    .fetch_one(&mut tx)
    .await?;

    sqlx::query!(
        r#"INSERT INTO "solar_system_ambassador_roster_addresses" ("roster_id", "email")
           SELECT ?, "value" FROM json_each(?)"#,
        roster_id,
        addresses,
    )
    .execute(&mut tx)
    .await?;

    tx.commit().await?;
    Ok(())
}

pub async fn history(_req: &Request) -> Result<SsaHistoryResponse, Error> {
    read_history(db()).await
}

/// Every roster, in the order loaded: orrery's in orrery's order, then
/// those loaded here in theirs.
async fn read_rosters(pool: &SqlitePool) -> Result<Vec<SsaRoster>, Error> {
    let rows = sqlx::query!(
        r#"SELECT r."roster_id" AS "roster_id!", r."as_of", r."uploaded", r."source",
                  u."primary_email" AS "uploaded_by?"
           FROM "solar_system_ambassador_rosters" r
           LEFT JOIN "users" u ON u."user_id" = r."uploaded_by"
           ORDER BY r."orrery_id" IS NULL, r."orrery_id", r."roster_id""#
    )
    .fetch_all(pool)
    .await?;

    let mut rosters = Vec::with_capacity(rows.len());

    for row in rows {
        let addresses = sqlx::query_scalar!(
            r#"SELECT "email" FROM "solar_system_ambassador_roster_addresses"
               WHERE "roster_id" = ?
               ORDER BY "email""#,
            row.roster_id,
        )
        .fetch_all(pool)
        .await?;

        rosters.push(SsaRoster {
            as_of: row.as_of,
            uploaded: row.uploaded,
            uploaded_by: row.uploaded_by,
            source: row.source,
            addresses,
        });
    }

    Ok(rosters)
}

/// One account matching a roster address, with the evidence it is dated by.
struct AccountRow {
    user_id: String,
    address: String,
    /// Every address the account holds, a JSON array.
    addresses: String,
    joined: String,
    hour1_completed_at: Option<String>,
    foundations_badge: Option<String>,
    champion_certificate: Option<String>,
    ambassador: Option<String>,
}

/// Every account whose address is on any roster, once for each roster
/// address it matched, with when it reached each milestone.
async fn read_accounts(pool: &SqlitePool) -> Result<Vec<SsaAccount>, Error> {
    let foundations_badge = Badge::FoundationsOfCitizenScience.badgeclass();

    let rows = sqlx::query_as!(
        AccountRow,
        r#"WITH "roster" AS (
               SELECT DISTINCT "email" AS "address"
               FROM "solar_system_ambassador_roster_addresses"
           ),
           "held" AS (
               SELECT "user_id", "email" FROM "emails"
               UNION
               SELECT "user_id", "primary_email" FROM "users"
           ),
           "matched" AS (
               SELECT DISTINCT r."address", h."user_id"
               FROM "held" h
               JOIN "roster" r ON lower(trim(h."email")) = r."address"
           )
           SELECT m."user_id" AS "user_id!",
                  m."address" AS "address!",
                  (SELECT json_group_array(a."email") FROM
                     (SELECT h."email" FROM "held" h
                       WHERE h."user_id" = m."user_id" ORDER BY h."email") a)
                      AS "addresses!: String",
                  u."date_joined" AS "joined!",
                  (SELECT f."hour1_completed_at" FROM "foundations_progress" f
                    WHERE f."user_id" = m."user_id") AS "hour1_completed_at?: String",
                  (SELECT min(b."when") FROM "user_badges" b
                    WHERE b."user_id" = m."user_id" AND b."badgeclass" = ?)
                      AS "foundations_badge?: String",
                  (SELECT min(c."created_at") FROM "certificates" c
                    WHERE c."user_id" = m."user_id" AND c."mode" = 'champion')
                      AS "champion_certificate?: String",
                  (SELECT u."ambassador" FROM "ambassador_directory_members" a
                    WHERE a."user_id" = m."user_id") AS "ambassador?: String"
           FROM "matched" m
           JOIN "users" u ON u."user_id" = m."user_id"
           ORDER BY m."address", u."date_joined""#,
        foundations_badge,
    )
    .fetch_all(pool)
    .await?;

    rows.into_iter()
        .map(|row| {
            Ok(SsaAccount {
                user_id: row.user_id.parse()?,
                foundations_training: row
                    .hour1_completed_at
                    .as_deref()
                    .map(|hour1| completion(hour1, row.foundations_badge.as_deref()).to_string()),
                address: row.address,
                addresses: serde_json::from_str(&row.addresses)?,
                joined: row.joined,
                foundations_badge: row.foundations_badge,
                champion_certificate: row.champion_certificate,
                ambassador: row.ambassador,
            })
        })
        .collect()
}

async fn read_history(pool: &SqlitePool) -> Result<SsaHistoryResponse, Error> {
    Ok(SsaHistoryResponse {
        rosters: read_rosters(pool).await?,
        accounts: read_accounts(pool).await?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use assert2::check;

    const ADA: &str = "01HQ3Z8Y6V2N4J5K7M8P9R0S1A";
    const BEA: &str = "01HQ3Z8Y6V2N4J5K7M8P9R0S1B";
    const CY: &str = "01HQ3Z8Y6V2N4J5K7M8P9R0S1C";

    /// Stand-ins for the tables and the view the queries read, holding only
    /// the columns they read, and the rosters' own tables.
    async fn pool() -> SqlitePool {
        let pool = sqlx::sqlite::SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .expect("pool");

        for statement in [
            r#"CREATE TABLE "users" ("user_id" TEXT NOT NULL UNIQUE, "date_joined" TEXT NOT NULL,
                   "primary_email" TEXT NOT NULL DEFAULT '', "ambassador" TEXT)"#,
            r#"CREATE TABLE "solar_system_ambassadors" ("id" INTEGER PRIMARY KEY)"#,
            r#"CREATE TABLE "emails" ("user_id" TEXT NOT NULL, "email" TEXT NOT NULL)"#,
            r#"CREATE TABLE "foundations_progress" ("user_id" TEXT PRIMARY KEY,
                   "hour1_completed_at" TEXT)"#,
            r#"CREATE TABLE "user_badges" ("user_id" TEXT NOT NULL, "badgeclass" TEXT NOT NULL,
                   "when" TEXT NOT NULL)"#,
            r#"CREATE TABLE "certificates" ("user_id" TEXT NOT NULL, "mode" TEXT NOT NULL,
                   "created_at" TEXT NOT NULL)"#,
            r#"CREATE TABLE "ambassador_directory_members" ("user_id" TEXT NOT NULL)"#,
        ] {
            sqlx::query(statement).execute(&pool).await.expect("schema");
        }

        sqlx::raw_sql(include_str!(
            "../migrations/20261207205425_solar_system_ambassador_rosters.up.sql"
        ))
        .execute(&pool)
        .await
        .expect("schema");

        pool
    }

    fn orrery(id: i64, as_of: &str, emails: &[&str]) -> OrreryRoster {
        OrreryRoster {
            id,
            as_of: as_of.to_string(),
            uploaded: format!("{as_of}T12:00:00Z"),
            emails: emails.iter().map(|email| email.to_string()).collect(),
        }
    }

    async fn run(pool: &SqlitePool, statement: &'static str, binds: &[&str]) {
        let mut query = sqlx::query(statement);

        for bind in binds {
            query = query.bind(bind.to_string());
        }

        query.execute(pool).await.unwrap();
    }

    /// Each roster's date, source and addresses, in the order read.
    async fn rosters(pool: &SqlitePool) -> Vec<(String, String, Vec<String>)> {
        read_rosters(pool)
            .await
            .unwrap()
            .into_iter()
            .map(|roster| (roster.as_of, roster.source, roster.addresses))
            .collect()
    }

    fn strings(items: &[&str]) -> Vec<String> {
        items.iter().map(|item| item.to_string()).collect()
    }

    #[tokio::test]
    async fn the_mirror_follows_orrery_and_keeps_rosters_loaded_here() {
        let pool = pool().await;
        run(
            &pool,
            r#"INSERT INTO "users" ("user_id", "date_joined", "primary_email")
               VALUES (?, '2020-01-01T00:00:00Z', 'staff@example.invalid')"#,
            &[ADA],
        )
        .await;

        mirror(
            &pool,
            &[orrery(
                7,
                "2025-12-01",
                &[
                    " A@Example.Invalid ",
                    "b@example.invalid",
                    "a@example.invalid",
                    "",
                ],
            )],
        )
        .await
        .unwrap();

        load(
            &pool,
            &SsaRosterLoad {
                as_of: "2026-06-01".to_string(),
                source: "roster.xlsx".to_string(),
                addresses: strings(&["local@example.invalid"]),
                uploaded_by: ADA.parse().unwrap(),
            },
            TimeString::now(),
        )
        .await
        .unwrap();

        // Orrery loads a roster dated earlier than hydra's, and changes its
        // first. The copies stay in orrery's order, ahead of hydra's own.
        mirror(
            &pool,
            &[
                orrery(7, "2025-12-01", &["a@example.invalid", "c@example.invalid"]),
                orrery(9, "2025-11-15", &["d@example.invalid"]),
            ],
        )
        .await
        .unwrap();

        check!(
            rosters(&pool).await
                == [
                    (
                        "2025-12-01".to_string(),
                        String::new(),
                        strings(&["a@example.invalid", "c@example.invalid"])
                    ),
                    (
                        "2025-11-15".to_string(),
                        String::new(),
                        strings(&["d@example.invalid"])
                    ),
                    (
                        "2026-06-01".to_string(),
                        "roster.xlsx".to_string(),
                        strings(&["local@example.invalid"])
                    ),
                ]
        );

        let loaded_here = read_rosters(&pool).await.unwrap().pop().unwrap();
        check!(loaded_here.uploaded_by.as_deref() == Some("staff@example.invalid"));

        // A roster deleted in orrery goes, addresses and all.
        mirror(&pool, &[orrery(9, "2025-11-15", &["d@example.invalid"])])
            .await
            .unwrap();

        check!(rosters(&pool).await.len() == 2);

        let orphans: i64 = sqlx::query_scalar(
            r#"SELECT count(*) FROM "solar_system_ambassador_roster_addresses"
               WHERE "roster_id" NOT IN (SELECT "roster_id" FROM "solar_system_ambassador_rosters")"#,
        )
        .fetch_one(&pool)
        .await
        .unwrap();
        check!(orphans == 0);
    }

    #[tokio::test]
    async fn the_mirror_refuses_a_roster_that_is_not_dated() {
        let pool = pool().await;

        check!(
            mirror(&pool, &[orrery(1, "December", &["a@example.invalid"])])
                .await
                .is_err()
        );
        check!(rosters(&pool).await.is_empty());
    }

    #[tokio::test]
    async fn accounts_match_any_roster_on_any_address_and_are_dated_by_their_evidence() {
        let pool = pool().await;

        mirror(
            &pool,
            &[
                orrery(
                    1,
                    "2025-12-01",
                    &["ada@example.invalid", "bea@example.invalid"],
                ),
                // A later roster that drops Bea and names somebody new.
                orrery(
                    2,
                    "2026-06-01",
                    &["ada@example.invalid", "dee@example.invalid"],
                ),
            ],
        )
        .await
        .unwrap();

        // Bea's roster address is her primary address, which `emails`
        // gives to Cy, whose orrery account named it too.
        for (user, joined, primary, ambassador) in [
            (
                ADA,
                "2025-01-02T03:04:05Z",
                "ada.primary@example.invalid",
                Some("2026-02-03 10:00:00.5+00"),
            ),
            (
                BEA,
                "2025-03-04T05:06:07Z",
                "Bea@example.invalid",
                Some("2026-04-05T10:00:00Z"),
            ),
            (CY, "2025-05-06T07:08:09Z", "cy@example.invalid", None),
        ] {
            sqlx::query(
                r#"INSERT INTO "users" ("user_id", "date_joined", "primary_email", "ambassador")
                   VALUES (?, ?, ?, ?)"#,
            )
            .bind(user)
            .bind(joined)
            .bind(primary)
            .bind(ambassador)
            .execute(&pool)
            .await
            .unwrap();
        }

        // Ada matches on her second address, in another case; Bea on her
        // primary address alone; Cy, who holds Bea's address in `emails`,
        // matches it too but has reached nothing.
        for (user, email) in [
            (ADA, "ada.primary@example.invalid"),
            (ADA, "Ada@Example.Invalid"),
            (BEA, "bea.other@example.invalid"),
            (CY, "cy@example.invalid"),
            (CY, "bea@example.invalid"),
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
            // Ada's badge came before the module's first step was stamped,
            // so it dates her training too.
            (
                r#"INSERT INTO "foundations_progress" VALUES (?, '2026-01-10T00:00:00Z')"#,
                vec![ADA],
            ),
            (
                r#"INSERT INTO "user_badges" VALUES (?, ?, '2026-01-05T00:00:00Z')"#,
                vec![ADA, badge],
            ),
            // A badge without the module's first step is no training.
            (
                r#"INSERT INTO "user_badges" VALUES (?, ?, '2026-02-01T00:00:00Z')"#,
                vec![BEA, badge],
            ),
            (
                r#"INSERT INTO "certificates" VALUES (?, 'champion', '2026-03-01T00:00:00Z')"#,
                vec![BEA],
            ),
            (
                r#"INSERT INTO "certificates" VALUES (?, 'other', '2026-03-01T00:00:00Z')"#,
                vec![ADA],
            ),
            // Only a directory member is an Ambassador, whatever the column
            // says: Bea has the date but is not a member.
            (
                r#"INSERT INTO "ambassador_directory_members" VALUES (?)"#,
                vec![ADA],
            ),
            (
                r#"INSERT INTO "ambassador_directory_members" VALUES (?)"#,
                vec![CY],
            ),
        ] {
            run(&pool, statement, &binds).await;
        }

        let response = read_history(&pool).await.unwrap();

        check!(
            response.accounts
                == [
                    SsaAccount {
                        user_id: ADA.parse().unwrap(),
                        address: "ada@example.invalid".to_string(),
                        addresses: strings(&["Ada@Example.Invalid", "ada.primary@example.invalid"]),
                        joined: "2025-01-02T03:04:05Z".to_string(),
                        foundations_training: Some("2026-01-05T00:00:00Z".to_string()),
                        foundations_badge: Some("2026-01-05T00:00:00Z".to_string()),
                        champion_certificate: None,
                        ambassador: Some("2026-02-03 10:00:00.5+00".to_string()),
                    },
                    SsaAccount {
                        user_id: BEA.parse().unwrap(),
                        address: "bea@example.invalid".to_string(),
                        addresses: strings(&["Bea@example.invalid", "bea.other@example.invalid"]),
                        joined: "2025-03-04T05:06:07Z".to_string(),
                        foundations_training: None,
                        foundations_badge: Some("2026-02-01T00:00:00Z".to_string()),
                        champion_certificate: Some("2026-03-01T00:00:00Z".to_string()),
                        ambassador: None,
                    },
                    SsaAccount {
                        user_id: CY.parse().unwrap(),
                        address: "bea@example.invalid".to_string(),
                        addresses: strings(&["bea@example.invalid", "cy@example.invalid"]),
                        joined: "2025-05-06T07:08:09Z".to_string(),
                        ..SsaAccount::default()
                    },
                ]
        );

        // The report sees Bea on the first roster and not on the second.
        use common::ssa_progress::report::Milestone;
        let history = response.history(&Default::default(), &[]).unwrap();
        let day = |text| Day::parse(text).unwrap();
        check!(
            history
                .as_of(day("2026-05-31"))
                .count(Milestone::ChampionCertificate)
                == 1
        );
        check!(
            history
                .as_of(day("2026-06-01"))
                .count(Milestone::ChampionCertificate)
                == 0
        );
        check!(
            history
                .as_of(day("2026-06-01"))
                .count(Milestone::Ambassador)
                == 1
        );
    }
}
