//! The webinars on SciStarter's Zoom account, which the Solar System
//! Ambassadors report counts Do NASA Science LIVE registrations and
//! attendance from (`common::ssa_progress::dnsl`).
//!
//! Staff import the account with the button on `/ssa-progress`. While orrery
//! keeps the copies it is orrery's button, and this is a copy of orrery's,
//! read from `/staff/sync/zoom_webinars`; once hydra keeps them it is
//! hydra's, and the import writes here itself ([`import`], which reads Zoom
//! through [`api`]). The two never both read Zoom, whose rate limits they
//! would share.
//!
//! Orrery's feed pages by `(imported, id)`, and every
//! import sets `imported` on each webinar it finds, so after an import every
//! webinar comes again, whole, and replaces the copy of it ([`mirror`]).
//! Webinars are never deleted on orrery's side, so there is nothing else to
//! follow. Each is known by Zoom's id for it, the same on both sites.
//!
//! The report reads only the webinars whose topic names DNSL, by the same
//! rule the report itself keeps them by, a page of their parts at a time
//! (`user.ssa.webinars`, [`page`]): the history only grows, so no one
//! message could hold it for long. Every change to the copy counts up its
//! version ([`VERSION`]), so that a reader whose pages span a change can
//! tell, and start again.

use std::collections::HashMap;

use anyhow::{Error, anyhow};

mod api;
mod import;

use async_nats::service::Request;
use common::{
    message::dashboard::{
        SsaAttendee, SsaOccurrence, SsaRegistrant, SsaSession, SsaWebinar, SsaWebinarsPage,
        SsaWebinarsRequest,
    },
    report_kit::day::Day,
    service::decode_structured_message,
    shared::db,
    ssa_progress::dnsl::is_dnsl,
    transaction::Immediate,
};
pub use import::zoom_import;
use jiff::Timestamp;
use serde::Deserialize;
use sqlx::{SqliteConnection, SqlitePool};

/// How the feed is asked for its first page: from before anything.
pub const START: &str = "1900-01-01T00:00:00Z";

/// The `misc` key under which the copy's version is counted, one more for
/// each change to it.
const VERSION: &str = "zoom-webinar-copy-version";

/// A webinar, whole, as orrery's feed gives it.
#[derive(Debug, Clone, Deserialize)]
pub struct OrreryWebinar {
    /// Orrery's id for it, which the feed's cursor names.
    pub id: i64,
    pub zoom_id: i64,
    pub topic: String,
    /// IANA; the days below are in it.
    pub timezone: String,
    /// RFC 3339: the feed's cursor, with `id`.
    pub imported: String,
    pub registrants_read: Option<String>,
    pub occurrences: Vec<OrreryOccurrence>,
    pub registrants: Vec<OrreryRegistrant>,
    pub sessions: Vec<OrrerySession>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct OrreryOccurrence {
    /// Blank for a webinar that happens once.
    pub occurrence_id: String,
    pub start: String,
    /// `YYYY-MM-DD`, in the webinar's time zone.
    pub day: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct OrreryRegistrant {
    pub registrant_id: String,
    pub email: String,
    pub name: String,
    pub registered: String,
    /// The `occurrence_id`s they registered for.
    pub occurrences: Vec<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct OrrerySession {
    pub uuid: String,
    pub start: String,
    /// `YYYY-MM-DD`, in the webinar's time zone.
    pub day: String,
    pub report_read: String,
    pub attendance: Vec<OrreryJoin>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct OrreryJoin {
    /// Blank for someone who joined without registering.
    pub registrant_id: String,
    pub email: String,
    pub name: String,
    pub joined: String,
    pub left: Option<String>,
    pub seconds: i64,
}

/// A timestamp as the copy keeps it: RFC 3339 in UTC, so that its day is
/// the one the report counts and timestamps compare as text.
fn stored(at: Timestamp) -> String {
    at.to_string()
}

/// `when`, a timestamp with any offset.
fn timestamp(when: &str) -> Result<Timestamp, Error> {
    when.parse()
        .map_err(|err| anyhow!("{when:?} is not a timestamp: {err}"))
}

/// `day`, checked to be one.
fn checked_day(day: &str) -> Result<String, Error> {
    Day::parse(day)
        .filter(|_| day.len() == 10)
        .map(|_| day.to_string())
        .ok_or_else(|| anyhow!("{day:?} is not a day"))
}

/// One scheduled time of a webinar, as the copy is written.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Occurrence {
    /// Blank for a webinar that happens once.
    id: String,
    start: Timestamp,
    /// `YYYY-MM-DD`, in the webinar's time zone.
    day: String,
}

/// Someone registered for a webinar, as the copy is written.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Registrant {
    id: String,
    email: String,
    name: String,
    registered: Timestamp,
    /// The [`Occurrence::id`]s they registered for.
    occurrences: Vec<String>,
}

/// A time a webinar was held, with its attendance, as the copy is written.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Session {
    uuid: String,
    start: Timestamp,
    /// `YYYY-MM-DD`, in the webinar's time zone.
    day: String,
    /// When its participant report was read.
    read: Timestamp,
    attendance: Vec<Join>,
}

/// One join of a session.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Join {
    /// Blank for someone who joined without registering.
    registrant_id: String,
    email: String,
    name: String,
    joined: Timestamp,
    left: Option<Timestamp>,
    seconds: i64,
}

impl OrreryOccurrence {
    fn written(&self) -> Result<Occurrence, Error> {
        Ok(Occurrence {
            id: self.occurrence_id.clone(),
            start: timestamp(&self.start)?,
            day: checked_day(&self.day)?,
        })
    }
}

impl OrreryRegistrant {
    fn written(&self) -> Result<Registrant, Error> {
        Ok(Registrant {
            id: self.registrant_id.clone(),
            email: self.email.clone(),
            name: self.name.clone(),
            registered: timestamp(&self.registered)?,
            occurrences: self.occurrences.clone(),
        })
    }
}

impl OrrerySession {
    fn written(&self) -> Result<Session, Error> {
        Ok(Session {
            uuid: self.uuid.clone(),
            start: timestamp(&self.start)?,
            day: checked_day(&self.day)?,
            read: timestamp(&self.report_read)?,
            attendance: self
                .attendance
                .iter()
                .map(|join| {
                    Ok(Join {
                        registrant_id: join.registrant_id.clone(),
                        email: join.email.clone(),
                        name: join.name.clone(),
                        joined: timestamp(&join.joined)?,
                        left: join.left.as_deref().map(timestamp).transpose()?,
                        seconds: join.seconds,
                    })
                })
                .collect::<Result<_, Error>>()?,
        })
    }
}

pub async fn mirror_orrery(webinars: &[OrreryWebinar]) -> Result<(), Error> {
    mirror(db(), webinars).await
}

/// Replace the copy of each of `webinars` with it, in one transaction.
async fn mirror(pool: &SqlitePool, webinars: &[OrreryWebinar]) -> Result<(), Error> {
    let mut tx = Immediate::begin_with_retry(pool, None, None).await?;

    for webinar in webinars {
        let occurrences = webinar
            .occurrences
            .iter()
            .map(OrreryOccurrence::written)
            .collect::<Result<Vec<_>, _>>()?;
        let registrants = webinar
            .registrants
            .iter()
            .map(OrreryRegistrant::written)
            .collect::<Result<Vec<_>, _>>()?;
        let sessions = webinar
            .sessions
            .iter()
            .map(OrrerySession::written)
            .collect::<Result<Vec<_>, _>>()?;
        let registrants_read = webinar
            .registrants_read
            .as_deref()
            .map(timestamp)
            .transpose()?;

        // Whole: its occurrences, registrants and sessions go with it.
        sqlx::query!(
            r#"DELETE FROM "zoom_webinars" WHERE "zoom_id" = ?"#,
            webinar.zoom_id,
        )
        .execute(&mut tx)
        .await?;

        write_webinar(
            &mut tx,
            webinar.zoom_id,
            &webinar.topic,
            &webinar.timezone,
            timestamp(&webinar.imported)?,
        )
        .await?;
        write_schedule(
            &mut tx,
            webinar.zoom_id,
            registrants_read,
            &occurrences,
            &registrants,
        )
        .await?;
        for session in &sessions {
            write_session(&mut tx, webinar.zoom_id, session).await?;
        }
    }

    count_change(&mut tx).await?;
    tx.commit().await?;
    Ok(())
}

/// Writes a webinar found at `imported`, keeping whatever of it the copy
/// already holds.
async fn write_webinar(
    tx: &mut Immediate,
    zoom_id: i64,
    topic: &str,
    timezone: &str,
    imported: Timestamp,
) -> Result<(), Error> {
    let imported = stored(imported);
    sqlx::query!(
        r#"INSERT INTO "zoom_webinars" ("zoom_id", "topic", "timezone", "imported")
           VALUES (?, ?, ?, ?)
           ON CONFLICT ("zoom_id") DO UPDATE SET
               "topic" = excluded."topic",
               "timezone" = excluded."timezone",
               "imported" = excluded."imported""#,
        zoom_id,
        topic,
        timezone,
        imported,
    )
    .execute(&mut *tx)
    .await?;
    Ok(())
}

/// Replaces webinar `zoom_id`'s occurrences and registrants, read at
/// `read`, if that's known.
async fn write_schedule(
    tx: &mut Immediate,
    zoom_id: i64,
    read: Option<Timestamp>,
    occurrences: &[Occurrence],
    registrants: &[Registrant],
) -> Result<(), Error> {
    // The registrants' links to the occurrences go with them.
    sqlx::query!(
        r#"DELETE FROM "zoom_registrants" WHERE "zoom_id" = ?"#,
        zoom_id
    )
    .execute(&mut *tx)
    .await?;
    sqlx::query!(
        r#"DELETE FROM "zoom_webinar_occurrences" WHERE "zoom_id" = ?"#,
        zoom_id
    )
    .execute(&mut *tx)
    .await?;

    let mut keys: HashMap<&str, i64> = HashMap::new();
    for occurrence in occurrences {
        let start = stored(occurrence.start);
        let key = sqlx::query_scalar!(
            r#"INSERT INTO "zoom_webinar_occurrences" ("zoom_id", "occurrence_id", "start", "day")
               VALUES (?, ?, ?, ?)
               RETURNING "occurrence_key" AS "occurrence_key!""#,
            zoom_id,
            occurrence.id,
            start,
            occurrence.day,
        )
        .fetch_one(&mut *tx)
        .await?;
        keys.insert(&occurrence.id, key);
    }

    for registrant in registrants {
        let registered = stored(registrant.registered);
        let key = sqlx::query_scalar!(
            r#"INSERT INTO "zoom_registrants"
                   ("zoom_id", "registrant_id", "email", "name", "registered")
               VALUES (?, ?, ?, ?, ?)
               RETURNING "registrant_key" AS "registrant_key!""#,
            zoom_id,
            registrant.id,
            registrant.email,
            registrant.name,
            registered,
        )
        .fetch_one(&mut *tx)
        .await?;

        for occurrence_id in &registrant.occurrences {
            let occurrence = keys.get(occurrence_id.as_str()).ok_or_else(|| {
                anyhow!(
                    "webinar {zoom_id}'s registrant {} names occurrence {occurrence_id:?}, which it doesn't have",
                    registrant.id
                )
            })?;
            sqlx::query!(
                r#"INSERT INTO "zoom_registrant_occurrences" ("registrant_key", "occurrence_key")
                   VALUES (?, ?)
                   ON CONFLICT DO NOTHING"#,
                key,
                occurrence,
            )
            .execute(&mut *tx)
            .await?;
        }
    }

    let read = read.map(stored);
    sqlx::query!(
        r#"UPDATE "zoom_webinars" SET "registrants_read" = ? WHERE "zoom_id" = ?"#,
        read,
        zoom_id,
    )
    .execute(&mut *tx)
    .await?;
    Ok(())
}

/// Writes `session` of webinar `zoom_id`, replacing its attendance. A
/// session is Zoom's, by its uuid; were one ever filed under another
/// webinar, the latest word on it holds.
async fn write_session(tx: &mut Immediate, zoom_id: i64, session: &Session) -> Result<(), Error> {
    let start = stored(session.start);
    let read = stored(session.read);
    let key = sqlx::query_scalar!(
        r#"INSERT INTO "zoom_webinar_sessions" ("zoom_id", "uuid", "start", "day", "report_read")
           VALUES (?, ?, ?, ?, ?)
           ON CONFLICT ("uuid") DO UPDATE SET
               "zoom_id" = excluded."zoom_id",
               "start" = excluded."start",
               "day" = excluded."day",
               "report_read" = excluded."report_read"
           RETURNING "session_key" AS "session_key!""#,
        zoom_id,
        session.uuid,
        start,
        session.day,
        read,
    )
    .fetch_one(&mut *tx)
    .await?;

    sqlx::query!(
        r#"DELETE FROM "zoom_attendance" WHERE "session_key" = ?"#,
        key
    )
    .execute(&mut *tx)
    .await?;

    for join in &session.attendance {
        let joined = stored(join.joined);
        let left = join.left.map(stored);
        sqlx::query!(
            r#"INSERT INTO "zoom_attendance"
                   ("session_key", "registrant_id", "email", "name", "joined", "left", "seconds")
               VALUES (?, ?, ?, ?, ?, ?, ?)"#,
            key,
            join.registrant_id,
            join.email,
            join.name,
            joined,
            left,
            join.seconds,
        )
        .execute(&mut *tx)
        .await?;
    }
    Ok(())
}

/// Counts a change to the copy, in the transaction that makes it.
async fn count_change(tx: &mut Immediate) -> Result<(), Error> {
    sqlx::query!(
        r#"INSERT INTO "misc" ("key", "value") VALUES (?, 1)
           ON CONFLICT ("key") DO UPDATE SET "value" = "value" + 1"#,
        VERSION,
    )
    .execute(&mut *tx)
    .await?;
    Ok(())
}

/// `user.ssa.webinars`: the page of the DNSL webinars' parts the request
/// asks for, with the version of the copy it was read from.
pub async fn page(req: &Request) -> Result<SsaWebinarsPage, Error> {
    let request: SsaWebinarsRequest = decode_structured_message(req.message.clone())?;
    page_of(db(), request).await
}

async fn page_of(pool: &SqlitePool, request: SsaWebinarsRequest) -> Result<SsaWebinarsPage, Error> {
    // One read, so that the version is the copy's the parts come from.
    let mut tx = pool.begin().await?;
    let version: i64 = sqlx::query_scalar!(
        r#"SELECT "value" AS "value: i64" FROM "misc" WHERE "key" = ?"#,
        VERSION,
    )
    .fetch_optional(&mut *tx)
    .await?
    .unwrap_or(0);
    let (webinars, imported) = read(&mut tx).await?;
    tx.commit().await?;

    Ok(SsaWebinarsPage::of(
        version,
        imported,
        SsaWebinar::parts(&webinars),
        request.start,
    ))
}

/// The DNSL webinars, whole, as the report reads them, and when the Zoom
/// account was last imported, if it ever has been.
async fn read(conn: &mut SqliteConnection) -> Result<(Vec<SsaWebinar>, Option<String>), Error> {
    let imported = sqlx::query_scalar!(
        r#"SELECT max("imported") AS "imported?: String" FROM "zoom_webinars""#
    )
    .fetch_one(&mut *conn)
    .await?;

    let mut webinars: Vec<(i64, SsaWebinar)> =
        sqlx::query!(r#"SELECT "zoom_id", "topic" FROM "zoom_webinars" ORDER BY "zoom_id""#)
            .fetch_all(&mut *conn)
            .await?
            .into_iter()
            .filter(|row| is_dnsl(&row.topic))
            .map(|row| {
                (
                    row.zoom_id,
                    SsaWebinar {
                        topic: row.topic,
                        ..SsaWebinar::default()
                    },
                )
            })
            .collect();
    let place: HashMap<i64, usize> = webinars
        .iter()
        .enumerate()
        .map(|(index, (zoom_id, _))| (*zoom_id, index))
        .collect();
    let ids = serde_json::to_string(&place.keys().collect::<Vec<_>>())?;

    for row in sqlx::query!(
        r#"SELECT "zoom_id", "occurrence_id", "day"
           FROM "zoom_webinar_occurrences"
           WHERE "zoom_id" IN (SELECT "value" FROM json_each(?))
           ORDER BY "start", "occurrence_key""#,
        ids,
    )
    .fetch_all(&mut *conn)
    .await?
    {
        webinars[place[&row.zoom_id]]
            .1
            .occurrences
            .push(SsaOccurrence {
                id: row.occurrence_id,
                day: row.day,
            });
    }

    for row in sqlx::query!(
        r#"SELECT r."zoom_id", r."registrant_id", r."email", r."registered",
                  (SELECT json_group_array(o."occurrence_id")
                   FROM "zoom_registrant_occurrences" l
                   JOIN "zoom_webinar_occurrences" o ON o."occurrence_key" = l."occurrence_key"
                   WHERE l."registrant_key" = r."registrant_key") AS "occurrences!: String"
           FROM "zoom_registrants" r
           WHERE r."zoom_id" IN (SELECT "value" FROM json_each(?))
           ORDER BY r."registrant_key""#,
        ids,
    )
    .fetch_all(&mut *conn)
    .await?
    {
        webinars[place[&row.zoom_id]]
            .1
            .registrants
            .push(SsaRegistrant {
                id: row.registrant_id,
                email: row.email,
                registered: row.registered,
                occurrences: serde_json::from_str(&row.occurrences)?,
            });
    }

    let mut attendees: HashMap<i64, Vec<SsaAttendee>> = HashMap::new();
    for row in sqlx::query!(
        r#"SELECT a."session_key", a."registrant_id", a."email", a."joined"
           FROM "zoom_attendance" a
           JOIN "zoom_webinar_sessions" s ON s."session_key" = a."session_key"
           WHERE s."zoom_id" IN (SELECT "value" FROM json_each(?))
           ORDER BY a."joined", a."attendance_key""#,
        ids,
    )
    .fetch_all(&mut *conn)
    .await?
    {
        attendees
            .entry(row.session_key)
            .or_default()
            .push(SsaAttendee {
                registrant: row.registrant_id,
                email: row.email,
                joined: row.joined,
            });
    }

    for row in sqlx::query!(
        r#"SELECT "session_key", "zoom_id", "day"
           FROM "zoom_webinar_sessions"
           WHERE "zoom_id" IN (SELECT "value" FROM json_each(?))
           ORDER BY "start", "session_key""#,
        ids,
    )
    .fetch_all(&mut *conn)
    .await?
    {
        webinars[place[&row.zoom_id]].1.sessions.push(SsaSession {
            day: row.day,
            attendees: attendees.remove(&row.session_key).unwrap_or_default(),
        });
    }

    Ok((
        webinars.into_iter().map(|(_, webinar)| webinar).collect(),
        imported,
    ))
}

#[cfg(test)]
mod tests;
