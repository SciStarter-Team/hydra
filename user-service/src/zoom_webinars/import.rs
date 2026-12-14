//! The import: every webinar on the account, with its schedule, its
//! registrants and the attendance of each of its sessions, written over the
//! copy (`user.ssa.zoom_import`). A port of orrery's `src/zoom/import.rs`,
//! which does the same over orrery's copy until hydra keeps the copies.
//!
//! Zoom is read first, all of it, and the copy written afterwards in one
//! transaction, so an import that fails part way changes nothing, and the
//! report never reads a copy half written. Two imports asked for at once
//! take turns, so that Zoom isn't read twice over at the same time.
//!
//! **What is read again.** A webinar's schedule and registrants are read
//! each time until registration has closed: once they were read a day or
//! more after its last occurrence started, the copy is final and kept as it
//! is. A session's attendance report is final once it was read a day or more
//! after the session started, by which time Zoom has finished it. A webinar
//! or session Zoom no longer lists stays in the copy as it was.
//!
//! **Days.** Each occurrence and session is given the day it started in the
//! webinar's time zone, which is the day its audience knows it by.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use anyhow::{Error, anyhow};
use async_nats::service::Request;
use common::{
    message::dashboard::SsaZoomImported, primary::CopyKeeper, report_kit::format::thousands,
    shared::db, transaction::Immediate,
};
use jiff::{SignedDuration, Timestamp, tz::TimeZone};
use serde_json::Value;
use sqlx::SqlitePool;
use tokio::sync::Mutex;

use super::{
    Join, Occurrence, Registrant, Session,
    api::{Failure, Zoom, uuid_segment},
    count_change, write_schedule, write_session, write_webinar,
};

/// How long after a start Zoom's records of it are final.
const SETTLED_AFTER: SignedDuration = SignedDuration::from_hours(24);

/// Zoom's code for a user without a webinar licence, asked for their
/// webinars.
const NO_WEBINAR_PLAN: i64 = 200;

/// Zoom's `type` for a recurring webinar with no fixed time, which has no
/// schedule.
const RECURRING_UNSCHEDULED: i64 = 6;

/// Zoom's `type` for a recurring webinar with fixed times.
const RECURRING_SCHEDULED: i64 = 9;

/// Held through each import, so that two take turns.
static IMPORTING: Mutex<()> = Mutex::const_new(());

/// What an import read.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
struct Imported {
    /// Webinars on the account.
    webinars: usize,
    /// Registrations read, of webinars still taking them.
    registrations: usize,
    /// Sessions whose attendance was read.
    reports: usize,
    /// Joins in those sessions' reports.
    joins: usize,
    /// Sessions Zoom gave no attendance report for.
    unavailable: usize,
}

impl Imported {
    /// What was read, in a sentence or two for staff, worded as orrery's.
    fn summary(&self) -> String {
        let count = |n: usize, one: &str, many: &str| {
            format!(
                "{} {}",
                thousands(n as i64),
                if n == 1 { one } else { many }
            )
        };

        let mut summary = format!(
            "Imported {} from Zoom, reading {} and the attendance of {} ({}).",
            count(self.webinars, "webinar", "webinars"),
            count(self.registrations, "registration", "registrations"),
            count(self.reports, "session", "sessions"),
            count(self.joins, "join", "joins"),
        );

        if self.unavailable > 0 {
            summary.push_str(&format!(
                " Zoom had no attendance report for {}.",
                count(self.unavailable, "session", "sessions"),
            ));
        }

        summary
    }
}

/// `user.ssa.zoom_import`: reads the account's webinars from Zoom and writes
/// them over the copy, answering with what was read. Refused while orrery
/// keeps the copies: orrery imports then, and this copy follows its.
pub async fn zoom_import(_req: &Request) -> Result<SsaZoomImported, Error> {
    if CopyKeeper::now().orrery_keeps_copies() {
        return Err(anyhow!(
            "Orrery imports from Zoom until hydra keeps the copies."
        ));
    }

    let _turn = IMPORTING.lock().await;
    let imported = import(db()).await?;
    eprintln!("zoom: {:?}", imported);
    Ok(SsaZoomImported {
        summary: imported.summary(),
    })
}

async fn import(pool: &SqlitePool) -> Result<Imported, Error> {
    let known = Known::read(pool).await?;
    let zoom = Zoom::connect().await?;
    let mut imported = Imported::default();
    let mut webinars = Vec::new();

    for id in webinar_ids(&zoom).await? {
        webinars.push(read_webinar(&zoom, id, &known, &mut imported).await?);
    }

    imported.webinars = webinars.len();
    write(pool, &webinars, Timestamp::now()).await?;
    Ok(imported)
}

/// What the copy already holds that decides what is read again.
#[derive(Debug, Default)]
struct Known {
    /// When each webinar's registrants were last read, by Zoom's id.
    registrants_read: HashMap<i64, Timestamp>,
    /// When each session's report was last read, by its UUID.
    reports_read: HashMap<String, Timestamp>,
}

impl Known {
    async fn read(pool: &SqlitePool) -> Result<Known, Error> {
        let registrants_read = sqlx::query!(
            r#"SELECT "zoom_id", "registrants_read" AS "read!"
               FROM "zoom_webinars"
               WHERE "registrants_read" IS NOT NULL"#
        )
        .fetch_all(pool)
        .await?
        .into_iter()
        .map(|row| Ok((row.zoom_id, row.read.parse()?)))
        .collect::<Result<_, Error>>()?;

        let reports_read =
            sqlx::query!(r#"SELECT "uuid", "report_read" FROM "zoom_webinar_sessions""#)
                .fetch_all(pool)
                .await?
                .into_iter()
                .map(|row| Ok((row.uuid, row.report_read.parse()?)))
                .collect::<Result<_, Error>>()?;

        Ok(Known {
            registrants_read,
            reports_read,
        })
    }
}

/// Whether a record of something that started at `start`, read at `read`,
/// is final. Something with no start never is.
fn settled(read: Option<Timestamp>, start: Option<Timestamp>) -> bool {
    matches!((read, start), (Some(read), Some(start)) if read >= start + SETTLED_AFTER)
}

/// A webinar as read from Zoom.
#[derive(Debug)]
struct Webinar {
    zoom_id: i64,
    topic: String,
    timezone: String,
    /// `None` when the copy's is final and kept.
    schedule: Option<Schedule>,
    /// Those whose attendance was read; the copy keeps the others.
    sessions: Vec<Session>,
}

/// A webinar's occurrences and registrants, read together.
#[derive(Debug)]
struct Schedule {
    read: Timestamp,
    occurrences: Vec<Occurrence>,
    registrants: Vec<Registrant>,
}

/// A time Zoom gives, if it gives one.
fn timestamp(value: &Value) -> Option<Timestamp> {
    value.as_str()?.parse().ok()
}

/// The day `at` falls on in `zone`, `YYYY-MM-DD`, or in UTC when Zoom gave
/// no zone the time zone database knows.
fn local_day(at: Timestamp, zone: &str) -> String {
    let zone = TimeZone::get(zone).unwrap_or(TimeZone::UTC);
    at.to_zoned(zone).date().to_string()
}

/// The ids of every webinar of every active user on the account.
async fn webinar_ids(zoom: &Zoom) -> Result<BTreeSet<i64>, Error> {
    let users = zoom
        .list("/users", &[("status", "active")], "users")
        .await?;
    let mut ids = BTreeSet::new();

    for user in users {
        let Some(user) = user["id"].as_str() else {
            continue;
        };

        match zoom
            .list(
                &format!("/users/{user}/webinars"),
                &[("type", "scheduled")],
                "webinars",
            )
            .await
        {
            Ok(webinars) => ids.extend(webinars.iter().filter_map(|w| w["id"].as_i64())),
            Err(Failure::Refused {
                code: NO_WEBINAR_PLAN,
                ..
            }) => {}
            Err(failure) => return Err(failure.into()),
        }
    }

    Ok(ids)
}

/// One webinar, reading again only what is not yet final.
async fn read_webinar(
    zoom: &Zoom,
    id: i64,
    known: &Known,
    imported: &mut Imported,
) -> Result<Webinar, Error> {
    let details = zoom
        .get(
            &format!("/webinars/{id}"),
            &[("show_previous_occurrences", "true")],
        )
        .await?;
    let timezone = details["timezone"].as_str().unwrap_or_default().to_string();
    let occurrences = occurrences(&details, &timezone);
    let last_start = occurrences.iter().map(|occurrence| occurrence.start).max();

    let schedule = if settled(known.registrants_read.get(&id).copied(), last_start) {
        None
    } else {
        let read = Timestamp::now();
        let registrants = registrants(zoom, id, &details, &occurrences).await?;
        imported.registrations += registrants.len();

        Some(Schedule {
            read,
            occurrences,
            registrants,
        })
    };

    let sessions = sessions(zoom, id, &timezone, known, imported).await?;

    Ok(Webinar {
        zoom_id: id,
        topic: details["topic"].as_str().unwrap_or_default().to_string(),
        timezone,
        schedule,
        sessions,
    })
}

/// A webinar's occurrences, from its details: those listed for a recurring
/// webinar, or its one start for a webinar that happens once.
///
/// Those Zoom marks deleted are kept. Staff delete an occurrence to move
/// its registrants to another webinar for the same day, and registrations
/// still name it.
fn occurrences(details: &Value, timezone: &str) -> Vec<Occurrence> {
    let listed: Vec<Occurrence> = details["occurrences"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|occurrence| {
            let start = timestamp(&occurrence["start_time"])?;

            Some(Occurrence {
                id: occurrence["occurrence_id"].as_str()?.to_string(),
                start,
                day: local_day(start, timezone),
            })
        })
        .collect();

    if !listed.is_empty() || details["type"].as_i64() == Some(RECURRING_UNSCHEDULED) {
        return listed;
    }

    timestamp(&details["start_time"])
        .map(|start| Occurrence {
            id: String::new(),
            start,
            day: local_day(start, timezone),
        })
        .into_iter()
        .collect()
}

/// A registrant, from Zoom's listing.
fn registrant(value: &Value) -> Option<Registrant> {
    let name = format!(
        "{} {}",
        value["first_name"].as_str().unwrap_or_default(),
        value["last_name"].as_str().unwrap_or_default(),
    );

    Some(Registrant {
        id: value["id"].as_str()?.to_string(),
        email: value["email"]
            .as_str()
            .unwrap_or_default()
            .trim()
            .to_string(),
        name: name.trim().to_string(),
        registered: timestamp(&value["create_time"])?,
        occurrences: Vec::new(),
    })
}

/// A webinar's approved registrants, each with the occurrences they
/// registered for. A webinar that registers people for occurrences one by
/// one is asked about each; otherwise a registration is for all of them.
async fn registrants(
    zoom: &Zoom,
    id: i64,
    details: &Value,
    occurrences: &[Occurrence],
) -> Result<Vec<Registrant>, Error> {
    let path = format!("/webinars/{id}/registrants");
    let by_occurrence = details["type"].as_i64() == Some(RECURRING_SCHEDULED)
        && matches!(
            details["settings"]["registration_type"].as_i64(),
            Some(2 | 3)
        );

    let mut found: BTreeMap<String, (Registrant, BTreeSet<String>)> = BTreeMap::new();

    for value in zoom.list(&path, &[], "registrants").await? {
        if let Some(registrant) = registrant(&value) {
            found
                .entry(registrant.id.clone())
                .or_insert((registrant, BTreeSet::new()));
        }
    }

    if by_occurrence {
        for occurrence in occurrences {
            for value in zoom
                .list(&path, &[("occurrence_id", &occurrence.id)], "registrants")
                .await?
            {
                let Some(registrant) = registrant(&value) else {
                    continue;
                };

                found
                    .entry(registrant.id.clone())
                    .or_insert((registrant, BTreeSet::new()))
                    .1
                    .insert(occurrence.id.clone());
            }
        }
    } else {
        let all: BTreeSet<String> = occurrences
            .iter()
            .map(|occurrence| occurrence.id.clone())
            .collect();
        for (_, registered_for) in found.values_mut() {
            *registered_for = all.clone();
        }
    }

    Ok(found
        .into_values()
        .map(|(registrant, registered_for)| Registrant {
            occurrences: registered_for.into_iter().collect(),
            ..registrant
        })
        .collect())
}

/// The webinar's sessions whose attendance is not yet final, with it.
async fn sessions(
    zoom: &Zoom,
    id: i64,
    timezone: &str,
    known: &Known,
    imported: &mut Imported,
) -> Result<Vec<Session>, Error> {
    let instances = zoom
        .get(&format!("/past_webinars/{id}/instances"), &[])
        .await?;
    let mut sessions = Vec::new();

    for instance in instances["webinars"].as_array().into_iter().flatten() {
        let (Some(uuid), Some(start)) = (
            instance["uuid"].as_str(),
            timestamp(&instance["start_time"]),
        ) else {
            continue;
        };

        if settled(known.reports_read.get(uuid).copied(), Some(start)) {
            continue;
        }

        let read = Timestamp::now();
        let rows = match zoom
            .list(
                &format!("/report/webinars/{}/participants", uuid_segment(uuid)),
                &[("include_fields", "registrant_id")],
                "participants",
            )
            .await
        {
            Ok(rows) => rows,
            // Zoom keeps reports only so long, and has none for a session
            // still under way. Whatever the copy holds is kept.
            Err(Failure::Refused {
                status,
                code,
                message,
            }) if status.is_client_error() && !matches!(status.as_u16(), 401 | 403 | 429) => {
                eprintln!(
                    "zoom: no attendance report for session {uuid} of webinar {id}: {status} ({code}) {message}"
                );
                imported.unavailable += 1;
                continue;
            }
            Err(failure) => return Err(failure.into()),
        };

        let attendance: Vec<Join> = rows.iter().filter_map(join).collect();

        imported.reports += 1;
        imported.joins += attendance.len();
        sessions.push(Session {
            uuid: uuid.to_string(),
            start,
            day: local_day(start, timezone),
            read,
            attendance,
        });
    }

    Ok(sessions)
}

/// A join, from a participant report's row.
fn join(row: &Value) -> Option<Join> {
    Some(Join {
        registrant_id: row["registrant_id"]
            .as_str()
            .unwrap_or_default()
            .to_string(),
        email: row["user_email"]
            .as_str()
            .unwrap_or_default()
            .trim()
            .to_string(),
        name: row["name"].as_str().unwrap_or_default().to_string(),
        joined: timestamp(&row["join_time"])?,
        left: timestamp(&row["leave_time"]),
        seconds: row["duration"].as_i64().unwrap_or_default(),
    })
}

/// Writes what was read, found at `imported`, over the copy.
async fn write(pool: &SqlitePool, webinars: &[Webinar], imported: Timestamp) -> Result<(), Error> {
    let mut tx = Immediate::begin_with_retry(pool, None, None).await?;

    for webinar in webinars {
        write_webinar(
            &mut tx,
            webinar.zoom_id,
            &webinar.topic,
            &webinar.timezone,
            imported,
        )
        .await?;

        if let Some(schedule) = &webinar.schedule {
            write_schedule(
                &mut tx,
                webinar.zoom_id,
                Some(schedule.read),
                &schedule.occurrences,
                &schedule.registrants,
            )
            .await?;
        }

        for session in &webinar.sessions {
            write_session(&mut tx, webinar.zoom_id, session).await?;
        }
    }

    count_change(&mut tx).await?;
    tx.commit().await?;
    Ok(())
}

#[cfg(test)]
mod tests;
