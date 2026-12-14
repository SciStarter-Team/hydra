use std::str::FromStr;

use assert2::check;
use serde_json::json;
use sqlx::sqlite::{SqliteConnectOptions, SqlitePoolOptions};

use super::*;
use crate::zoom_webinars::{SsaWebinarsRequest, page_of};

fn at(text: &str) -> Timestamp {
    text.parse().unwrap()
}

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
        "../../../migrations/20261212015826_zoom_webinars.up.sql"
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

#[test]
fn a_record_is_final_once_read_a_day_after_it_started() {
    let start = at("2026-11-19T19:00:00Z");

    check!(!settled(None, Some(start)));
    check!(!settled(Some(at("2026-11-20T18:59:59Z")), Some(start)));
    check!(settled(Some(at("2026-11-20T19:00:00Z")), Some(start)));
    check!(!settled(Some(at("2027-01-01T00:00:00Z")), None));
}

#[test]
fn an_evening_session_is_on_its_own_day_where_it_is_held() {
    let start = at("2026-12-18T00:30:00Z");

    check!(local_day(start, "America/New_York") == "2026-12-17");
    check!(local_day(start, "") == "2026-12-18");
    check!(local_day(start, "Not/A_Zone") == "2026-12-18");
}

#[test]
fn a_recurring_webinar_has_its_listed_occurrences_deleted_or_not() {
    let details = json!({
        "type": 9,
        "start_time": "2026-11-20T15:00:00Z",
        "occurrences": [
            {"occurrence_id": "1797534000000", "start_time": "2026-12-17T19:00:00Z", "status": "available"},
            {"occurrence_id": "1797620400000", "start_time": "2026-12-17T23:00:00Z", "status": "available"},
            {"occurrence_id": "1800306000000", "start_time": "2027-01-21T19:00:00Z", "status": "deleted"}
        ]
    });
    let found = occurrences(&details, "America/New_York");

    check!(found.len() == 3);
    check!(found[0].id == "1797534000000");
    check!(found[1].day == "2026-12-17");
    check!(found[2].day == "2027-01-21");
}

#[test]
fn a_webinar_held_once_has_one_occurrence_and_one_with_no_schedule_none() {
    let once = occurrences(
        &json!({"type": 5, "start_time": "2026-11-19T23:00:00Z"}),
        "America/New_York",
    );
    check!(once.len() == 1);
    check!(once[0].id.is_empty());

    let unscheduled = occurrences(
        &json!({"type": 6, "start_time": "2026-11-19T23:00:00Z"}),
        "America/New_York",
    );
    check!(unscheduled.is_empty());
}

#[test]
fn a_registrant_is_read_with_their_name_together() {
    let read = registrant(&json!({
        "id": "abc",
        "email": " SSA@example.org ",
        "first_name": "Ada",
        "last_name": "",
        "create_time": "2026-11-01T12:00:00Z"
    }))
    .unwrap();

    check!(read.email == "SSA@example.org");
    check!(read.name == "Ada");
    check!(read.registered == at("2026-11-01T12:00:00Z"));
    check!(registrant(&json!({"email": "x@example.org"})).is_none());
}

#[test]
fn a_join_is_read_from_its_report_row() {
    let read = join(&json!({
        "registrant_id": "abc",
        "user_email": " SSA@example.org ",
        "name": "Ada",
        "join_time": "2026-11-20T00:01:00Z",
        "leave_time": "2026-11-20T01:00:00Z",
        "duration": 3540
    }))
    .unwrap();

    check!(read.registrant_id == "abc");
    check!(read.email == "SSA@example.org");
    check!(read.left == Some(at("2026-11-20T01:00:00Z")));
    check!(read.seconds == 3540);
    check!(join(&json!({"name": "No time"})).is_none());
}

#[test]
fn the_summary_says_what_was_read() {
    let imported = Imported {
        webinars: 24,
        registrations: 1040,
        reports: 1,
        joins: 389,
        unavailable: 2,
    };

    check!(
        imported.summary()
            == "Imported 24 webinars from Zoom, reading 1,040 registrations and the attendance of 1 session (389 joins). Zoom had no attendance report for 2 sessions."
    );
}

/// A DNSL webinar as read from Zoom, its schedule read at `read` (or kept,
/// when `None`), with a session whose attendance was read.
fn webinar_read(schedule: Option<&str>, attendee: &str) -> Webinar {
    let occurrence = Occurrence {
        id: "1763600400000".to_string(),
        start: at("2026-11-20T01:00:00Z"),
        day: "2026-11-19".to_string(),
    };
    Webinar {
        zoom_id: 81234567890,
        topic: "Do NASA Science LIVE: Comets".to_string(),
        timezone: "America/New_York".to_string(),
        schedule: schedule.map(|read| Schedule {
            read: at(read),
            occurrences: vec![occurrence.clone()],
            registrants: vec![Registrant {
                id: "r1".to_string(),
                email: "ada@example.invalid".to_string(),
                name: "Ada".to_string(),
                registered: at("2026-11-01T12:00:00Z"),
                occurrences: vec![occurrence.id.clone()],
            }],
        }),
        sessions: vec![Session {
            uuid: "held==".to_string(),
            start: at("2026-11-20T01:00:00Z"),
            day: "2026-11-19".to_string(),
            read: at("2026-11-21T02:00:00Z"),
            attendance: vec![Join {
                registrant_id: String::new(),
                email: attendee.to_string(),
                name: String::new(),
                joined: at("2026-11-20T01:02:00Z"),
                left: None,
                seconds: 60,
            }],
        }],
    }
}

/// The copy, as the report reads it.
async fn copy(pool: &SqlitePool) -> (Vec<common::message::dashboard::SsaWebinar>, Option<String>) {
    let page = page_of(pool, SsaWebinarsRequest { start: 0 })
        .await
        .unwrap();
    check!(page.next.is_none());
    (
        common::message::dashboard::SsaWebinar::assemble(page.parts).unwrap(),
        page.zoom_imported,
    )
}

#[tokio::test]
async fn an_import_writes_what_it_read_and_keeps_what_it_did_not_read_again() {
    let pool = pool().await;

    write(
        &pool,
        &[webinar_read(
            Some("2026-11-02T00:00:00Z"),
            "bea@example.invalid",
        )],
        at("2026-11-21T02:00:00Z"),
    )
    .await
    .unwrap();

    let (webinars, imported) = copy(&pool).await;
    check!(imported.as_deref() == Some("2026-11-21T02:00:00Z"));
    check!(webinars[0].registrants[0].email == "ada@example.invalid");
    check!(webinars[0].registrants[0].occurrences == ["1763600400000"]);
    check!(webinars[0].sessions[0].attendees[0].email == "bea@example.invalid");

    // Read again with the schedule final and no sessions re-read: the
    // registrants and attendance stay as they were, and it's dated anew.
    let mut again = webinar_read(None, "");
    again.sessions.clear();
    write(&pool, &[again], at("2026-12-01T00:00:00Z"))
        .await
        .unwrap();

    let (webinars, imported) = copy(&pool).await;
    check!(imported.as_deref() == Some("2026-12-01T00:00:00Z"));
    check!(webinars[0].registrants.len() == 1);
    check!(webinars[0].sessions[0].attendees.len() == 1);

    // What's known decides what's read again next time.
    let known = Known::read(&pool).await.unwrap();
    check!(known.registrants_read[&81234567890] == at("2026-11-02T00:00:00Z"));
    check!(known.reports_read["held=="] == at("2026-11-21T02:00:00Z"));
}
