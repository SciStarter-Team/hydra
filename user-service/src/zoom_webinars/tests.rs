use std::str::FromStr;

use assert2::check;
use sqlx::sqlite::{SqliteConnectOptions, SqlitePoolOptions};

use super::*;

async fn pool() -> SqlitePool {
    let options = SqliteConnectOptions::from_str("sqlite::memory:")
        .expect("options")
        .foreign_keys(true);
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect_with(options)
        .await
        .expect("pool");

    sqlx::raw_sql(include_str!(
        "../../migrations/20261212015826_zoom_webinars.up.sql"
    ))
    .execute(&pool)
    .await
    .expect("schema");
    sqlx::query(
        r#"CREATE TABLE "misc" ("key" TEXT PRIMARY KEY NOT NULL, "value" ANY NOT NULL) STRICT"#,
    )
    .execute(&pool)
    .await
    .expect("schema");

    pool
}

/// Every page of the DNSL webinars, as the frontend reads them, put back
/// together, and when the account was last imported. Each page is of the
/// same version.
async fn read_all(pool: &SqlitePool) -> Result<(Vec<SsaWebinar>, Option<String>), Error> {
    let mut parts = Vec::new();
    let mut start = Some(0);
    let mut seen = None;
    while let Some(at) = start {
        let page = page_of(pool, SsaWebinarsRequest { start: at }).await?;
        check!(
            *seen.get_or_insert((page.version, page.zoom_imported.clone()))
                == (page.version, page.zoom_imported.clone())
        );
        parts.extend(page.parts);
        start = page.next;
    }
    Ok((
        SsaWebinar::assemble(parts)?,
        seen.and_then(|(_, imported)| imported),
    ))
}

/// The copy's version, as a page gives it.
async fn version(pool: &SqlitePool) -> i64 {
    page_of(pool, SsaWebinarsRequest { start: 0 })
        .await
        .unwrap()
        .version
}

/// A DNSL webinar of orrery's, held monthly on the 19th and 20th of November,
/// imported at `imported`, with one registrant for the 19th who attended,
/// and one practice session on the 18th that nobody registered for.
fn dnsl(imported: &str, registrant: &str) -> OrreryWebinar {
    OrreryWebinar {
        id: 7,
        zoom_id: 81234567890,
        topic: "Do NASA Science LIVE: Comets".to_string(),
        timezone: "America/New_York".to_string(),
        imported: imported.to_string(),
        registrants_read: Some("2026-12-11T18:00:00.5+00:00".to_string()),
        occurrences: vec![
            OrreryOccurrence {
                occurrence_id: "1763600400000".to_string(),
                start: "2026-11-20T01:00:00Z".to_string(),
                day: "2026-11-19".to_string(),
            },
            OrreryOccurrence {
                occurrence_id: "1763686800000".to_string(),
                start: "2026-11-21T01:00:00Z".to_string(),
                day: "2026-11-20".to_string(),
            },
        ],
        registrants: vec![OrreryRegistrant {
            registrant_id: "r1".to_string(),
            email: registrant.to_string(),
            name: "Ada".to_string(),
            registered: "2026-11-01T20:30:00-04:00".to_string(),
            occurrences: vec!["1763600400000".to_string()],
        }],
        sessions: vec![
            OrrerySession {
                uuid: "practice==".to_string(),
                start: "2026-11-18T23:00:00Z".to_string(),
                day: "2026-11-18".to_string(),
                report_read: "2026-11-20T00:00:00Z".to_string(),
                attendance: Vec::new(),
            },
            OrrerySession {
                uuid: "held==".to_string(),
                start: "2026-11-20T01:00:00Z".to_string(),
                day: "2026-11-19".to_string(),
                report_read: "2026-11-21T02:00:00Z".to_string(),
                attendance: vec![OrreryJoin {
                    registrant_id: "r1".to_string(),
                    email: String::new(),
                    name: "Ada".to_string(),
                    joined: "2026-11-20T01:02:00Z".to_string(),
                    left: None,
                    seconds: 3600,
                }],
            },
        ],
    }
}

#[tokio::test]
async fn a_webinar_is_copied_whole_with_its_times_in_utc() {
    let pool = pool().await;

    mirror(
        &pool,
        &[dnsl("2026-12-11T18:05:00.25Z", "ada@example.invalid")],
    )
    .await
    .unwrap();

    let (webinars, imported) = read_all(&pool).await.unwrap();

    check!(imported.as_deref() == Some("2026-12-11T18:05:00.25Z"));
    check!(
        webinars
            == [SsaWebinar {
                topic: "Do NASA Science LIVE: Comets".to_string(),
                occurrences: vec![
                    SsaOccurrence {
                        id: "1763600400000".to_string(),
                        day: "2026-11-19".to_string(),
                    },
                    SsaOccurrence {
                        id: "1763686800000".to_string(),
                        day: "2026-11-20".to_string(),
                    },
                ],
                registrants: vec![SsaRegistrant {
                    id: "r1".to_string(),
                    email: "ada@example.invalid".to_string(),
                    // 20:30 in New York is past midnight in UTC.
                    registered: "2026-11-02T00:30:00Z".to_string(),
                    occurrences: vec!["1763600400000".to_string()],
                }],
                sessions: vec![
                    SsaSession {
                        day: "2026-11-18".to_string(),
                        attendees: Vec::new(),
                    },
                    SsaSession {
                        day: "2026-11-19".to_string(),
                        attendees: vec![SsaAttendee {
                            registrant: "r1".to_string(),
                            email: String::new(),
                            joined: "2026-11-20T01:02:00Z".to_string(),
                        }],
                    },
                ],
            }]
    );
}

#[tokio::test]
async fn a_webinar_imported_again_replaces_its_copy() {
    let pool = pool().await;

    mirror(
        &pool,
        &[dnsl("2026-12-11T18:05:00Z", "ada@example.invalid")],
    )
    .await
    .unwrap();

    let mut again = dnsl("2026-12-12T09:00:00Z", "bea@example.invalid");
    again.registrants[0].registrant_id = "r2".to_string();
    again.registrants[0].occurrences.clear();
    again.sessions.truncate(1);
    mirror(&pool, &[again]).await.unwrap();

    let (webinars, imported) = read_all(&pool).await.unwrap();

    check!(imported.as_deref() == Some("2026-12-12T09:00:00Z"));
    check!(webinars.len() == 1);
    check!(webinars[0].registrants.len() == 1);
    check!(webinars[0].registrants[0].email == "bea@example.invalid");
    check!(webinars[0].registrants[0].occurrences.is_empty());
    check!(webinars[0].sessions.len() == 1);

    for table in [
        "zoom_webinar_occurrences",
        "zoom_registrants",
        "zoom_registrant_occurrences",
        "zoom_webinar_sessions",
        "zoom_attendance",
    ] {
        let rows: i64 = sqlx::query_scalar(sqlx::AssertSqlSafe(format!(
            r#"SELECT count(*) FROM "{table}""#
        )))
        .fetch_one(&pool)
        .await
        .unwrap();
        let expected = match table {
            "zoom_webinar_occurrences" => 2,
            "zoom_registrants" | "zoom_webinar_sessions" => 1,
            _ => 0,
        };
        check!(rows == expected, "{table}");
    }
}

#[tokio::test]
async fn only_dnsl_webinars_are_read_but_every_one_dates_the_import() {
    let pool = pool().await;

    let mut office_hours = dnsl("2026-12-12T09:00:00Z", "ada@example.invalid");
    office_hours.id = 8;
    office_hours.zoom_id = 89999999999;
    office_hours.topic = "Staff office hours".to_string();
    for session in &mut office_hours.sessions {
        session.uuid.insert_str(0, "office-");
    }

    mirror(
        &pool,
        &[
            dnsl("2026-12-11T18:05:00Z", "ada@example.invalid"),
            office_hours,
        ],
    )
    .await
    .unwrap();

    let (webinars, imported) = read_all(&pool).await.unwrap();

    check!(webinars.len() == 1);
    check!(webinars[0].topic == "Do NASA Science LIVE: Comets");
    check!(imported.as_deref() == Some("2026-12-12T09:00:00Z"));
}

#[tokio::test]
async fn nothing_imported_says_so() {
    let pool = pool().await;

    let (webinars, imported) = read_all(&pool).await.unwrap();

    check!(webinars.is_empty());
    check!(imported.is_none());
}

#[tokio::test]
async fn a_webinar_that_cannot_be_dated_is_refused_and_nothing_is_kept() {
    let pool = pool().await;

    let mut undated = dnsl("2026-12-11T18:05:00Z", "ada@example.invalid");
    undated.sessions[1].day = "19 Nov".to_string();

    check!(mirror(&pool, &[undated]).await.is_err());
    check!(read_all(&pool).await.unwrap().1.is_none());
}

#[tokio::test]
async fn each_change_to_the_copy_counts_up_its_version() {
    let pool = pool().await;
    check!(version(&pool).await == 0);

    mirror(
        &pool,
        &[dnsl("2026-12-11T18:05:00Z", "ada@example.invalid")],
    )
    .await
    .unwrap();
    check!(version(&pool).await == 1);

    mirror(
        &pool,
        &[dnsl("2026-12-12T09:00:00Z", "ada@example.invalid")],
    )
    .await
    .unwrap();
    check!(version(&pool).await == 2);

    // A change refused changes nothing, the version included.
    let mut undated = dnsl("2026-12-13T09:00:00Z", "ada@example.invalid");
    undated.occurrences[0].day = "soon".to_string();
    check!(mirror(&pool, &[undated]).await.is_err());
    check!(version(&pool).await == 2);
}

#[tokio::test]
async fn many_registrants_come_over_several_pages() {
    let pool = pool().await;

    let mut big = dnsl("2026-12-11T18:05:00Z", "ada@example.invalid");
    big.registrants = (0..1200)
        .map(|n| OrreryRegistrant {
            registrant_id: format!("r{n}"),
            email: format!("{n}@example.invalid"),
            name: String::new(),
            registered: "2026-11-01T12:00:00Z".to_string(),
            occurrences: vec!["1763600400000".to_string()],
        })
        .collect();
    mirror(&pool, &[big]).await.unwrap();

    let first = page_of(&pool, SsaWebinarsRequest { start: 0 })
        .await
        .unwrap();
    check!(first.next.is_some());

    let (webinars, _) = read_all(&pool).await.unwrap();
    check!(webinars.len() == 1);
    check!(webinars[0].registrants.len() == 1200);
    check!(webinars[0].registrants[1199].email == "1199@example.invalid");
    check!(webinars[0].sessions[1].attendees.len() == 1);
}
