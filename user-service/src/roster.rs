//! A project's roster, for its Participant Manager: everyone who has joined
//! it, and everyone who has saved it without joining, with the stars its
//! managers put on them. See `common::message::participants`.
//!
//! Protected accounts are left off, as orrery left them off: the roster
//! hands a project's managers a name and a way to write to it, and for the
//! people the flag covers, that they took part is itself what identifies
//! them.
//!
//! The members interested in a project, as its page shows a few of them
//! ([`interested`]), are drawn from the roster too, with those who like it.

use anyhow::{Error, bail};
use async_nats::service::Request;
use common::{
    message::{
        participants::{
            Interested, InterestedMember, InterestedRequest, Participant, ParticipantKind,
            RosterAmongRequest, RosterEntry, RosterFilters, RosterMatchingRequest, RosterRequest,
            RosterResponse, RosterSort, SortOrder, StarRequest,
        },
        user::display_name,
    },
    service::decode_structured_message,
    shared::db,
};
use sha2::{Digest, Sha256};
use sqlx::{QueryBuilder, Row, Sqlite, SqlitePool, sqlite::SqliteRow};
use ulid::Ulid;

/// The most people a page of the roster holds.
const MOST: u32 = 200;

/// The most people a page of `user.roster.matching` holds.
const MOST_MATCHING: u32 = 5000;

/// The most people `user.roster.among` is asked about, as many as one
/// message from the roster may go to by name.
const MOST_RECIPIENTS: usize = 500;

/// What's selected of each person on the roster, for a [`Participant`].
const PARTICIPANT: &str = r#"r."user_id", r."kind", r."since", r."activity", r."starred",
    r."consented", u."first_name", u."last_name", u."handle""#;

/// Starts a query over project `project_id`'s roster: everyone who joined
/// it, and everyone who saved it without joining, as `r`, with their
/// accounts, `u`, the protected left out; selecting `select`.
fn push_roster(query: &mut QueryBuilder<Sqlite>, project_id: &str, select: &str) {
    query.push(
        r#"WITH "roster" AS (
               SELECT j."user_id", 'joined' AS "kind", j."when" AS "since",
                      j."when" AS "activity", j."starred", j."consented"
               FROM "project_joins" j
               WHERE j."project_id" = "#,
    );
    query.push_bind(project_id.to_string());
    query.push(
        r#"
               UNION ALL
               SELECT b."user_id", 'saved', b."created", b."activity", b."starred", NULL
               FROM "bookmarks" b
               WHERE b."project_id" = "#,
    );
    query.push_bind(project_id.to_string());
    query.push(
        r#"
                 AND NOT EXISTS (
                     SELECT 1 FROM "project_joins" j
                     WHERE j."project_id" = b."project_id" AND j."user_id" = b."user_id")
           )
           SELECT "#,
    );
    query.push(select);
    query.push(
        r#"
           FROM "roster" r
           JOIN "users" u ON u."user_id" = r."user_id"
           WHERE NOT u."protected""#,
    );
}

/// Narrows the query to those `filters` lists.
fn push_filters(query: &mut QueryBuilder<Sqlite>, filters: &RosterFilters) {
    if let Some(kind) = filters.kind {
        query.push(r#" AND r."kind" = "#).push_bind(kind.key());
    }
    if let Some(starred) = filters.starred {
        query.push(r#" AND r."starred" = "#).push_bind(starred);
    }
    let search = filters.search.trim();
    if !search.is_empty() {
        query
            .push(r#" AND ((u."first_name" || ' ' || u."last_name" || ' ' || u."handle") LIKE "#)
            .push_bind(format!("%{}%", like_escaped(search)))
            .push(r#" ESCAPE '\'"#);
        if let Ok(number) = search.trim_start_matches('#').parse::<i64>() {
            query.push(r#" OR u."legacy_v3_id" = "#).push_bind(number);
        }
        if let Ok(id) = search.parse::<Ulid>() {
            query
                .push(r#" OR r."user_id" = "#)
                .push_bind(id.to_string());
        }
        query.push(")");
    }
}

/// What the query orders by, for `sort`: what's shown of it, so that
/// names sort as they read.
fn sort_sql(sort: RosterSort) -> &'static str {
    match sort {
        RosterSort::Name => {
            r#"lower(CASE WHEN u."first_name" = '' AND u."last_name" = '' THEN u."handle"
                     ELSE trim(u."first_name" || ' ' || u."last_name") END)"#
        }
        RosterSort::Kind => r#"r."kind""#,
        RosterSort::Since => r#"unixepoch(r."since", 'subsec')"#,
        RosterSort::Consent => r#"unixepoch(r."consented", 'subsec')"#,
        RosterSort::Starred => r#"r."starred""#,
    }
}

fn order_sql(order: SortOrder) -> &'static str {
    match order {
        SortOrder::Ascending => "ASC",
        SortOrder::Descending => "DESC",
    }
}

/// A row selected with [`PARTICIPANT`], as one; `None` for a row no longer
/// readable as one.
fn participant(row: &SqliteRow) -> Result<Option<Participant>, Error> {
    let user_id: String = row.try_get("user_id")?;
    let kind: String = row.try_get("kind")?;
    let (Ok(user_id), Some(kind)) = (user_id.parse(), ParticipantKind::from_key(&kind)) else {
        return Ok(None);
    };
    let first_name: String = row.try_get("first_name")?;
    let last_name: String = row.try_get("last_name")?;
    let handle: String = row.try_get("handle")?;
    Ok(Some(Participant {
        user_id,
        kind,
        name: display_name(&first_name, &last_name, &handle),
        since: row.try_get("since")?,
        activity: row.try_get("activity")?,
        starred: row.try_get("starred")?,
        consented: row.try_get("consented")?,
    }))
}

/// `user.roster.list`
pub async fn list(req: &Request) -> Result<RosterResponse, Error> {
    let request: RosterRequest = decode_structured_message(req.message.clone())?;
    list_page(db(), request).await
}

async fn list_page(pool: &SqlitePool, request: RosterRequest) -> Result<RosterResponse, Error> {
    let mut query = QueryBuilder::new("");
    push_roster(
        &mut query,
        &request.project_id.to_string(),
        &format!(r#"{PARTICIPANT}, COUNT(*) OVER () AS "total""#),
    );
    push_filters(&mut query, &request.filters);
    query
        .push(" ORDER BY ")
        .push(sort_sql(request.sort))
        .push(" ")
        .push(order_sql(request.order))
        .push(r#" NULLS LAST, r."user_id" LIMIT "#)
        .push_bind(request.limit.min(MOST))
        .push(" OFFSET ")
        .push_bind(request.offset);
    let rows = query.build().fetch_all(pool).await?;

    let total = match rows.first() {
        Some(row) => row.try_get::<i64, _>("total")? as u32,
        None => 0,
    };
    let mut participants = Vec::with_capacity(rows.len());
    for row in &rows {
        participants.extend(participant(row)?);
    }

    Ok(RosterResponse {
        total,
        participants,
    })
}

/// `user.roster.matching`
pub async fn matching(req: &Request) -> Result<Vec<RosterEntry>, Error> {
    let request: RosterMatchingRequest = decode_structured_message(req.message.clone())?;
    matching_page(db(), request).await
}

async fn matching_page(
    pool: &SqlitePool,
    request: RosterMatchingRequest,
) -> Result<Vec<RosterEntry>, Error> {
    let mut query = QueryBuilder::new("");
    push_roster(
        &mut query,
        &request.project_id.to_string(),
        r#"r."user_id", r."kind", r."activity""#,
    );
    push_filters(&mut query, &request.filters);
    if let Some(after) = request.after {
        query
            .push(r#" AND r."user_id" > "#)
            .push_bind(after.to_string());
    }
    query
        .push(r#" ORDER BY r."user_id" LIMIT "#)
        .push_bind(request.limit.min(MOST_MATCHING));
    let rows = query.build().fetch_all(pool).await?;

    let mut entries = Vec::with_capacity(rows.len());
    for row in &rows {
        let user_id: String = row.try_get("user_id")?;
        let kind: String = row.try_get("kind")?;
        if let (Ok(user_id), Some(kind)) = (user_id.parse(), ParticipantKind::from_key(&kind)) {
            entries.push(RosterEntry {
                user_id,
                kind,
                activity: row.try_get("activity")?,
            });
        }
    }
    Ok(entries)
}

/// `user.roster.among`
pub async fn among(req: &Request) -> Result<Vec<Participant>, Error> {
    let request: RosterAmongRequest = decode_structured_message(req.message.clone())?;
    among_roster(db(), request).await
}

async fn among_roster(
    pool: &SqlitePool,
    request: RosterAmongRequest,
) -> Result<Vec<Participant>, Error> {
    if request.user_ids.len() > MOST_RECIPIENTS {
        bail!("at most {MOST_RECIPIENTS} people may be asked about at once");
    }
    if request.user_ids.is_empty() {
        return Ok(Vec::new());
    }

    let mut query = QueryBuilder::new("");
    push_roster(&mut query, &request.project_id.to_string(), PARTICIPANT);
    query.push(r#" AND r."user_id" IN ("#);
    let mut ids = query.separated(", ");
    for user_id in &request.user_ids {
        ids.push_bind(user_id.to_string());
    }
    query.push(r#") ORDER BY r."user_id""#);
    let rows = query.build().fetch_all(pool).await?;

    let mut participants = Vec::with_capacity(rows.len());
    for row in &rows {
        participants.extend(participant(row)?);
    }
    Ok(participants)
}

/// `user.roster.interested`
pub async fn interested(req: &Request) -> Result<Interested, Error> {
    let request: InterestedRequest = decode_structured_message(req.message.clone())?;
    interested_in(db(), request).await
}

async fn interested_in(pool: &SqlitePool, request: InterestedRequest) -> Result<Interested, Error> {
    let project_id = request.project_id.to_string();
    let likers = serde_json::to_string(
        &request
            .likers
            .iter()
            .map(|user_id| user_id.to_string())
            .collect::<Vec<_>>(),
    )?;

    // Everyone interested whose account may be shown, and whether their
    // handle is an email address.
    let shown: Vec<(String, bool)> = sqlx::query_as(
        r#"WITH "interested" ("user_id") AS (
               SELECT "user_id" FROM "project_joins" WHERE "project_id" = ?1
               UNION SELECT "user_id" FROM "bookmarks" WHERE "project_id" = ?1
               UNION SELECT "value" FROM json_each(?2)
           )
           SELECT u."user_id", instr(u."handle", '@') > 0
           FROM "interested" i JOIN "users" u ON u."user_id" = i."user_id"
           WHERE u."public" = 1 AND u."protected" = 0 AND u."is_active" = 1
             AND u."is_staff" = 0 AND u."is_superuser" = 0 AND u."is_test" = 0
             AND u."is_agent" = 0
             AND trim(coalesce(u."handle", '')) != ''"#,
    )
    .bind(&project_id)
    .bind(&likers)
    .fetch_all(pool)
    .await?;

    // The same few every time for the project, and different few for each:
    // those whose digest with it comes first.
    let mut nameable: Vec<([u8; 32], &str)> = shown
        .iter()
        .filter(|(_, email_handle)| !email_handle)
        .map(|(user_id, _)| {
            let digest = Sha256::digest(format!("{project_id}:{user_id}"));
            (digest.into(), user_id.as_str())
        })
        .collect();
    nameable.sort_unstable();
    let chosen: Vec<&str> = nameable
        .iter()
        .take(request.sample as usize)
        .map(|(_, user_id)| *user_id)
        .collect();

    let mut sample = Vec::with_capacity(chosen.len());
    if !chosen.is_empty() {
        let mut query = QueryBuilder::new(
            r#"SELECT "user_id", coalesce("handle", ''), coalesce("first_name", ''),
                      coalesce("last_name", ''), coalesce("image", '')
               FROM "users" WHERE "user_id" IN ("#,
        );
        let mut ids = query.separated(", ");
        for user_id in &chosen {
            ids.push_bind(*user_id);
        }
        query.push(")");
        let mut found: Vec<(String, String, String, String, String)> =
            query.build_query_as().fetch_all(pool).await?;
        for user_id in &chosen {
            if let Some(at) = found.iter().position(|row| row.0 == *user_id) {
                let (user_id, handle, first_name, last_name, image) = found.swap_remove(at);
                sample.push(InterestedMember {
                    user_id: user_id.parse()?,
                    handle,
                    first_name: first_name.trim().to_string(),
                    last_name: last_name.trim().to_string(),
                    image: image.trim().to_string(),
                });
            }
        }
    }

    Ok(Interested {
        total: shown.len() as u64,
        sample,
    })
}

/// `text` with LIKE's wildcards and escape taken literally.
fn like_escaped(text: &str) -> String {
    let mut escaped = String::with_capacity(text.len());
    for c in text.chars() {
        if matches!(c, '%' | '_' | '\\') {
            escaped.push('\\');
        }
        escaped.push(c);
    }
    escaped
}

/// `user.roster.star`
pub async fn star(req: &Request) -> Result<bool, Error> {
    let request: StarRequest = decode_structured_message(req.message.clone())?;
    set_star(db(), request).await
}

async fn set_star(pool: &SqlitePool, request: StarRequest) -> Result<bool, Error> {
    let project_id = request.project_id.to_string();
    let user_id = request.user_id.to_string();

    let result = match request.kind {
        ParticipantKind::Joined => {
            sqlx::query!(
                r#"UPDATE "project_joins" SET "starred" = ?
                   WHERE "project_id" = ? AND "user_id" = ?"#,
                request.starred,
                project_id,
                user_id,
            )
            .execute(pool)
            .await?
        }
        ParticipantKind::Saved => {
            sqlx::query!(
                r#"UPDATE "bookmarks" SET "starred" = ?
                   WHERE "project_id" = ? AND "user_id" = ?"#,
                request.starred,
                project_id,
                user_id,
            )
            .execute(pool)
            .await?
        }
    };

    Ok(result.rows_affected() > 0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use assert2::check;

    const ADA: &str = "01HQ3Z8Y6V2N4J5K7M8P9R0S1A";
    const BEA: &str = "01HQ3Z8Y6V2N4J5K7M8P9R0S1B";
    const CY: &str = "01HQ3Z8Y6V2N4J5K7M8P9R0S1C";
    const DEE: &str = "01HQ3Z8Y6V2N4J5K7M8P9R0S1D";
    const PROJECT: &str = "01HQ3Z8Y6V2N4J5K7M8P9R0P01";

    /// Ada joined and saved; Bea saved, unstarred; Cy joined but is
    /// protected; Dee joined most recently.
    async fn pool() -> SqlitePool {
        let pool = SqlitePool::connect("sqlite::memory:").await.unwrap();

        for statement in [
            r#"CREATE TABLE "users" ("user_id" TEXT PRIMARY KEY,
                   "first_name" TEXT NOT NULL DEFAULT '', "last_name" TEXT NOT NULL DEFAULT '',
                   "handle" TEXT NOT NULL DEFAULT '', "protected" INTEGER NOT NULL DEFAULT 0,
                   "legacy_v3_id" INTEGER, "public" INTEGER NOT NULL DEFAULT 1,
                   "is_active" INTEGER NOT NULL DEFAULT 1, "is_staff" INTEGER NOT NULL DEFAULT 0,
                   "is_superuser" INTEGER NOT NULL DEFAULT 0, "is_test" INTEGER NOT NULL DEFAULT 0,
                   "is_agent" INTEGER NOT NULL DEFAULT 0, "image" TEXT)"#,
            r#"CREATE TABLE "project_joins" ("user_id" TEXT NOT NULL,
                   "project_id" TEXT NOT NULL, "when" TEXT NOT NULL,
                   "starred" BOOLEAN NOT NULL DEFAULT 1, "consented" TEXT,
                   PRIMARY KEY ("user_id", "project_id"))"#,
            r#"CREATE TABLE "bookmarks" ("user_id" TEXT NOT NULL,
                   "project_id" TEXT NOT NULL, "created" TEXT NOT NULL,
                   "activity" TEXT NOT NULL, "starred" BOOLEAN NOT NULL DEFAULT 1,
                   PRIMARY KEY ("user_id", "project_id"))"#,
        ] {
            sqlx::query(statement).execute(&pool).await.unwrap();
        }

        for (user, first, last, handle, protected, number) in [
            (ADA, "Ada", "Lovelace", "ada", false, Some(1815)),
            (BEA, "", "", "bea_100%", false, None),
            (CY, "Cy", "Young", "cy", true, Some(1867)),
            (DEE, "Dee", "", "dee", false, None),
        ] {
            sqlx::query(
                r#"INSERT INTO "users"
                   ("user_id", "first_name", "last_name", "handle", "protected", "legacy_v3_id")
                   VALUES (?, ?, ?, ?, ?, ?)"#,
            )
            .bind(user)
            .bind(first)
            .bind(last)
            .bind(handle)
            .bind(protected)
            .bind(number)
            .execute(&pool)
            .await
            .unwrap();
        }

        for (user, when) in [
            (ADA, "2026-01-01T00:00:00Z"),
            (CY, "2026-02-01T00:00:00Z"),
            (DEE, "2026-03-01T00:00:00Z"),
        ] {
            sqlx::query(r#"INSERT INTO "project_joins" VALUES (?, ?, ?, 1, NULL)"#)
                .bind(user)
                .bind(PROJECT)
                .bind(when)
                .execute(&pool)
                .await
                .unwrap();
        }

        for (user, starred) in [(ADA, true), (BEA, false)] {
            sqlx::query(
                r#"INSERT INTO "bookmarks"
                   VALUES (?, ?, '2026-01-15T00:00:00Z', '2026-04-01T00:00:00Z', ?)"#,
            )
            .bind(user)
            .bind(PROJECT)
            .bind(starred)
            .execute(&pool)
            .await
            .unwrap();
        }

        pool
    }

    fn everyone() -> RosterRequest {
        RosterRequest {
            project_id: PROJECT.parse().unwrap(),
            filters: RosterFilters::default(),
            sort: RosterSort::Since,
            order: SortOrder::Descending,
            offset: 0,
            limit: 10,
        }
    }

    fn searching(search: &str) -> RosterRequest {
        RosterRequest {
            filters: RosterFilters {
                search: search.to_string(),
                ..RosterFilters::default()
            },
            ..everyone()
        }
    }

    async fn names(pool: &SqlitePool, request: RosterRequest) -> Vec<String> {
        list_page(pool, request)
            .await
            .unwrap()
            .participants
            .into_iter()
            .map(|p| p.name)
            .collect()
    }

    #[tokio::test]
    async fn the_roster_lists_each_person_once_newest_first() {
        let roster = list_page(&pool().await, everyone()).await.unwrap();
        let names: Vec<&str> = roster
            .participants
            .iter()
            .map(|p| p.name.as_str())
            .collect();

        check!(roster.total == 3);
        check!(names == ["Dee", "bea_100%", "Ada Lovelace"]);
        check!(roster.participants[2].kind == ParticipantKind::Joined);
        check!(roster.participants[1].activity == "2026-04-01T00:00:00Z");
        check!(roster.participants[2].activity == "2026-01-01T00:00:00Z");
    }

    #[tokio::test]
    async fn the_roster_sorts_by_what_it_holds_either_way() {
        let pool = pool().await;
        let by = |sort, order| RosterRequest {
            sort,
            order,
            ..everyone()
        };

        check!(
            names(&pool, by(RosterSort::Name, SortOrder::Ascending)).await
                == ["Ada Lovelace", "bea_100%", "Dee"]
        );
        check!(
            names(&pool, by(RosterSort::Kind, SortOrder::Descending)).await
                == ["bea_100%", "Ada Lovelace", "Dee"]
        );
        check!(
            names(&pool, by(RosterSort::Starred, SortOrder::Ascending)).await
                == ["bea_100%", "Ada Lovelace", "Dee"]
        );
    }

    #[tokio::test]
    async fn the_roster_filters_by_kind_star_name_number_and_id() {
        let pool = pool().await;

        let saved = RosterRequest {
            filters: RosterFilters {
                kind: Some(ParticipantKind::Saved),
                ..RosterFilters::default()
            },
            ..everyone()
        };
        check!(list_page(&pool, saved).await.unwrap().total == 1);

        let unstarred = RosterRequest {
            filters: RosterFilters {
                starred: Some(false),
                ..RosterFilters::default()
            },
            ..everyone()
        };
        check!(names(&pool, unstarred).await == ["bea_100%"]);

        check!(names(&pool, searching("100%")).await == ["bea_100%"]);
        check!(names(&pool, searching("%")).await == ["bea_100%"]);
        check!(names(&pool, searching("#1815")).await == ["Ada Lovelace"]);
        check!(names(&pool, searching("1815")).await == ["Ada Lovelace"]);
        check!(names(&pool, searching(DEE)).await == ["Dee"]);
        check!(names(&pool, searching(&DEE.to_lowercase())).await == ["Dee"]);
        // The protected are never found, whatever they're searched by.
        check!(names(&pool, searching("1867")).await.is_empty());
    }

    #[tokio::test]
    async fn everyone_matching_comes_in_pages_by_id() {
        let pool = pool().await;
        let page = |after: Option<&str>| RosterMatchingRequest {
            project_id: PROJECT.parse().unwrap(),
            filters: RosterFilters::default(),
            after: after.map(|id| id.parse().unwrap()),
            limit: 2,
        };

        let first = matching_page(&pool, page(None)).await.unwrap();
        let ids: Vec<String> = first.iter().map(|e| e.user_id.to_string()).collect();
        check!(ids == [ADA, BEA]);
        check!(first[1].kind == ParticipantKind::Saved);

        let rest = matching_page(&pool, page(Some(BEA))).await.unwrap();
        check!(
            rest.iter()
                .map(|e| e.user_id.to_string())
                .collect::<Vec<_>>()
                == [DEE]
        );
    }

    #[tokio::test]
    async fn a_star_lands_on_the_row_it_names() {
        let pool = pool().await;
        let star = |user: &str, kind| StarRequest {
            project_id: PROJECT.parse().unwrap(),
            user_id: user.parse().unwrap(),
            kind,
            starred: false,
        };

        check!(
            set_star(&pool, star(DEE, ParticipantKind::Joined))
                .await
                .unwrap()
        );
        check!(
            !set_star(&pool, star(DEE, ParticipantKind::Saved))
                .await
                .unwrap()
        );
    }

    #[tokio::test]
    async fn only_the_listed_are_found_among_those_asked_about() {
        let request = RosterAmongRequest {
            project_id: PROJECT.parse().unwrap(),
            user_ids: [ADA, BEA, CY].map(|id| id.parse().unwrap()).to_vec(),
        };

        let found = among_roster(&pool().await, request).await.unwrap();

        check!(
            found
                .iter()
                .map(|p| p.user_id.to_string())
                .collect::<Vec<_>>()
                == [ADA, BEA]
        );
        check!(found[0].kind == ParticipantKind::Joined);
    }

    #[tokio::test]
    async fn the_interested_are_those_who_joined_saved_or_like_it_and_may_be_shown() {
        const EVE: &str = "01HQ3Z8Y6V2N4J5K7M8P9R0S1E";
        const MAIL: &str = "01HQ3Z8Y6V2N4J5K7M8P9R0S1F";
        const STAFF: &str = "01HQ3Z8Y6V2N4J5K7M8P9R0S1G";
        const SHY: &str = "01HQ3Z8Y6V2N4J5K7M8P9R0S1H";
        const NOBODY: &str = "01HQ3Z8Y6V2N4J5K7M8P9R0S1J";
        const AGENT: &str = "01HQ3Z8Y6V2N4J5K7M8P9R0S1K";

        let pool = pool().await;
        for (user, handle, staff, public, agent) in [
            (EVE, "eve", false, true, false),
            (MAIL, "mail@example.org", false, true, false),
            (STAFF, "staff", true, false, false),
            (SHY, "shy", false, false, false),
            (AGENT, "agent", false, true, true),
        ] {
            sqlx::query(
                r#"INSERT INTO "users" ("user_id", "handle", "is_staff", "public", "is_agent", "image")
                   VALUES (?, ?, ?, ?, ?, 'portraits/x.jpg')"#,
            )
            .bind(user)
            .bind(handle)
            .bind(staff)
            .bind(public)
            .bind(agent)
            .execute(&pool)
            .await
            .unwrap();
        }
        sqlx::query(
            r#"INSERT INTO "project_joins" VALUES (?, ?, '2026-05-01T00:00:00Z', 1, NULL)"#,
        )
        .bind(MAIL)
        .bind(PROJECT)
        .execute(&pool)
        .await
        .unwrap();

        let asking = |sample: u32| InterestedRequest {
            project_id: PROJECT.parse().unwrap(),
            // Ada likes it as well as having joined it; Nobody has no
            // account here.
            likers: [ADA, EVE, STAFF, SHY, NOBODY, AGENT]
                .map(|id| id.parse().unwrap())
                .to_vec(),
            sample,
        };

        let all = interested_in(&pool, asking(10)).await.unwrap();
        // Ada, Bea, Dee, Eve, and the one whose handle is an address; not
        // Cy, protected, staff, the private, or the agent account.
        check!(all.total == 5);
        let mut named: Vec<String> = all.sample.iter().map(|m| m.user_id.to_string()).collect();
        named.sort();
        check!(named == [ADA, BEA, DEE, EVE]);
        check!(all.sample.iter().all(|member| !member.handle.contains('@')));

        // The same few each time, the fewer the first of the more.
        let two = interested_in(&pool, asking(2)).await.unwrap();
        check!(two.total == 5);
        check!(two.sample[..] == all.sample[..2]);
        check!(interested_in(&pool, asking(10)).await.unwrap() == all);

        let eve = all
            .sample
            .iter()
            .find(|member| member.user_id.to_string() == EVE)
            .unwrap();
        check!(eve.image == "portraits/x.jpg");
        check!(eve.first_name.is_empty());
    }
}
