//! Importers for orrery's sync feeds.
//!
//! Each feed is paged with a watermark: the importer remembers how far it has
//! read and asks for everything after that. Which column the watermark follows
//! decides two things: whether every row crosses it, and whether a delivery
//! and an event are the same thing.
//!
//! Every row crosses a watermark only if the watermark follows the order rows
//! *arrive* in; one that follows any other order passes over every row that
//! arrives behind it, for good. Golinks, ratings and reviews page on `when`,
//! which orrery stamps as the row is created, so for them it is arrival order
//! and each row crosses exactly once -- provided the cursor carries the row's
//! id as well. Rows can share a `when`, so orrery pages on `(when, id)` and
//! re-sends any row at the bookmarked `when` whose id is past the one given.
//! A cursor that keeps only the `when` is handed its own last row again on
//! every poll.
//!
//! Participation does not. Its `when` is the moment the contribution was
//! made, which imports set from the past -- and one row dated in the future
//! once held the whole feed back for six months. Nor is an event written
//! once: later contributions fold into it. So it pages on the revision orrery
//! numbers every write with, and a delivery is a new state of an event that
//! [`participation_ledger`] turns into a change to the log; see
//! [`log_service::participation_feed`].
//!
//! Joins and bookmarks page on `activity`, which orrery bumps whenever the row
//! is touched. Those rows cross the watermark again on every change, and the
//! importer is handed an event it has already logged.
//!
//! So for joins and bookmarks a delivery is *not* an event, and they consult
//! [`ledger::claim`] before writing. Adding a feed that can deliver a row
//! twice means doing the same.

mod inat_history_repairs;
mod matching;

pub use inat_history_repairs::inat_history_repair_synchronize;

use anyhow::Result;
use serde::{Deserialize, Serialize};
use std::time::Duration;
use tokio::time::sleep;
use tokio_util::sync::CancellationToken;

use anyhow::Context;
use common::request_kind::{ClassifiedRequest, Evidence, RequestKind};
use futures::TryStreamExt;
use jiff::Timestamp;
use log_service::database::tables::ParticipationRow;
use log_service::database::{
    Database, get_sync_bookmark, get_sync_entry, get_sync_last_id, set_sync_bookmark,
    set_sync_last_id,
};
use log_service::ledger::{self, Feed};
use log_service::participation_feed::{self, FeedCursor, FeedItem};
use log_service::participation_ledger;
use log_service::participation_matching::{Claim, Group};
use std::str::FromStr;
use std::sync::Arc;

use crate::bridges::{BridgeCoverage, Contribution, Coverage};
use matching::Matcher;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BookmarkData {
    pub id: i32,
    pub when: String, // ISO 8601 timestamp string
    pub entity_ulid: String,
    pub user_ulid: String,
    pub active: bool,
    pub activity: String,          // ISO 8601 timestamp string
    pub contacted: Option<String>, // ISO 8601 timestamp string
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct JoinData {
    pub id: i32,
    pub when: String, // ISO 8601 timestamp string
    pub entity_ulid: String,
    pub user_ulid: String,
    pub active: bool,
    pub consented: Option<String>, // ISO 8601 timestamp string
    pub contacted: Option<String>, // ISO 8601 timestamp string
    pub explicit: bool,
    pub notified: bool,
    pub activity: String, // ISO 8601 timestamp string
    pub kind: i32,
    pub reason: String,
    pub url: Option<String>,
    pub slug: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RatingData {
    pub id: i32,
    pub when: String, // ISO 8601 timestamp string
    pub entity_ulid: String,
    pub user_ulid: Option<String>, // None for anonymous orrery ratings
    pub amount: i16,               // > 0 is a like; mirrors orrery rate_review_rating
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReviewData {
    pub id: i32,
    pub when: String, // ISO 8601 timestamp string
    pub entity_ulid: String,
    pub user_ulid: String,
    pub text: String,
    pub private: bool,
    pub checked: bool,
}

/// Watermark: the revision orrery numbers each write to an event with, with
/// a settling window re-read behind it. A delivery is the event as the write
/// left it, reconciled with what the log holds through
/// [`participation_ledger`]. See [`log_service::participation_feed`].
pub async fn participation_synchronize(
    database: Arc<Database>,
    cancellation_token: CancellationToken,
) {
    let client = crate::http::client();

    loop {
        if cancellation_token.is_cancelled() {
            println!("Participation sync cancelled, exiting gracefully");
            return;
        }

        let sleep_duration = match participation_pass(&database, &client, &cancellation_token).await
        {
            Ok(Pass::Read(rows)) => {
                println!("Participation sync read {rows} rows");
                Duration::from_secs(60 * 60)
            }
            Ok(Pass::NotStarted) => {
                eprintln!(
                    "Participation sync has no cursor; the participation-repair tool \
                     sets where it starts"
                );
                Duration::from_secs(60 * 60)
            }
            Ok(Pass::Cancelled) => return,
            Err(e) => {
                // The cursor is left where it was, so the next pass reads
                // from the same place, the failed write included.
                eprintln!("Participation sync pass failed: {e}");
                Duration::from_secs(60)
            }
        };

        tokio::select! {
            _ = sleep(sleep_duration) => {}
            _ = cancellation_token.cancelled() => {
                println!("Participation sync cancelled during sleep, exiting gracefully");
                return;
            }
        }
    }
}

enum Pass {
    /// Read the feed to its end, this many writes of it.
    Read(usize),
    NotStarted,
    Cancelled,
}

/// Read everything after the settled mark, in revision order, and move the
/// cursor.
///
/// Stops at the first write it cannot finish with: one it passed over would
/// be passed over for good once the cursor settled past it.
async fn participation_pass(
    database: &Database,
    client: &reqwest::Client,
    cancellation_token: &CancellationToken,
) -> Result<Pass> {
    let Some(cursor) = FeedCursor::load(database).await? else {
        return Ok(Pass::NotStarted);
    };

    // Fetched per pass, since accounts link and projects join between them.
    let coverage = BridgeCoverage::fetch().await?;
    let mut matcher = Matcher::load(database).await?;
    take_back_newly_covered(database, &coverage, &mut matcher).await?;
    let started = Timestamp::now();
    let mut read_through = cursor.settled;
    let mut rows = 0;

    loop {
        if cancellation_token.is_cancelled() {
            return Ok(Pass::Cancelled);
        }

        let page = participation_feed::fetch_page(client, read_through).await?;

        for item in &page {
            import_participation(database, &coverage, &mut matcher, item).await?;
            read_through = item.revision;
        }

        rows += page.len();

        if page.len() < participation_feed::PAGE_SIZE {
            break;
        }
    }

    cursor
        .after_pass(started, read_through, Timestamp::now())
        .store(database)
        .await?;

    Ok(Pass::Read(rows))
}

/// Take back what the log holds for events a bridge has come to cover since
/// they were last delivered, or match them with its rows where its coverage
/// is by matching.
///
/// A delivery is checked against coverage as it stands when it is read. But
/// an account can link a platform after its events were read, or its link
/// can reach here after them, and a project can join a bridge; orrery writes
/// nothing to the events then, so no delivery would bring them back.
async fn take_back_newly_covered(
    database: &Database,
    coverage: &BridgeCoverage,
    matcher: &mut Matcher<'_>,
) -> Result<()> {
    // Each with the origin of the bridge rows it is to be matched with, or
    // `None` where it is covered whole.
    let newly_covered: Vec<(i32, ParticipationRow, Option<i16>)> =
        participation_ledger::uncovered()
            .try_filter_map(|(source_id, row)| {
                let was_matched = matcher.was_matched(source_id);
                let found = match coverage.coverage(Contribution::of_row(&row), was_matched) {
                    Coverage::Not => None,
                    Coverage::Matched { .. } if was_matched => None,
                    Coverage::Matched { own_origin } => Some((source_id, row, Some(own_origin))),
                    Coverage::Whole => Some((source_id, row, None)),
                };
                std::future::ready(Ok(found))
            })
            .try_collect()
            .await?;

    for (source_id, row, matched_with) in newly_covered {
        let entry = participation_ledger::load(source_id).await?;

        match matched_with {
            Some(own_origin) => {
                // Not matched before, so it was logged whole: it holds every
                // repetition.
                let Some(group) = group_of(row.user_id.as_deref(), &row.entity_id, own_origin)
                else {
                    continue;
                };
                let claim = Claim {
                    source_id,
                    when: Timestamp::from_str(&row.when)?,
                    repetitions: entry.logged,
                };

                matcher.place(&group, claim).await?;
                settle(database, matcher, &group, None).await?;
            }
            None => {
                let left = matcher.leave(source_id).await?;
                let reconciliation = participation_ledger::cover(&entry);
                apply(
                    database,
                    source_id,
                    &entry,
                    &reconciliation,
                    participation_ledger::Cause::Coverage,
                )
                .await?;

                if let Some(left) = &left {
                    settle(database, matcher, left, None).await?;
                }
            }
        }
    }

    Ok(())
}

/// Bring the log into line with one write to an event.
async fn import_participation(
    database: &Database,
    coverage: &BridgeCoverage,
    matcher: &mut Matcher<'_>,
    item: &FeedItem,
) -> Result<()> {
    let was_matched = matcher.was_matched(item.id);
    let now = item.event.as_ref().map_or(Coverage::Not, |event| {
        coverage.coverage(Contribution::of_event(event), was_matched)
    });

    // Where the event is matched now, if it is, and the group it left.
    let (ledger_coverage, group, left) = match (now, &item.event) {
        (Coverage::Matched { own_origin }, Some(event)) => {
            let group = group_of(
                event.profile_user_ulid.as_deref(),
                &event.entity_ulid,
                own_origin,
            )
            .context("a matched event names an account")?;
            let claim = Claim {
                source_id: item.id,
                when: Timestamp::from_str(&event.when)?,
                repetitions: event.repetitions.max(0) as u32,
            };

            let left = matcher.place(&group, claim).await?;
            let (_, allocation) = matcher.allocation(&group).await?;
            let matched = allocation.get(&item.id).copied().unwrap_or(0);

            (
                participation_ledger::Coverage::Matched(matched),
                Some(group),
                left,
            )
        }
        (now, _) => {
            let left = matcher.leave(item.id).await?;
            let ledger_coverage = match now {
                Coverage::Whole => participation_ledger::Coverage::Whole,
                _ => participation_ledger::Coverage::Not,
            };

            (ledger_coverage, None, left)
        }
    };

    let entry = participation_ledger::load(item.id).await?;
    let reconciliation = participation_ledger::reconcile(
        &entry,
        item.id,
        item.event.as_ref(),
        ledger_coverage,
        Timestamp::now(),
    );

    apply(
        database,
        item.id,
        &entry,
        &reconciliation,
        participation_ledger::Cause::Delivery(item.revision),
    )
    .await?;

    // The events matched beside it share the bridge's rows with it, so a
    // change to it can change how many of theirs the rows account for.
    if let Some(group) = &group {
        settle(database, matcher, group, Some(item.id)).await?;
    }

    if let Some(left) = &left {
        settle(database, matcher, left, None).await?;
    }

    Ok(())
}

/// The group of bridge rows an event of `user_id`'s for `entity_id` is
/// matched with; an event of nobody's is matched with none.
fn group_of(user_id: Option<&str>, entity_id: &str, origin: i16) -> Option<Group> {
    Some(Group {
        user_id: user_id?.to_string(),
        entity_id: entity_id.to_string(),
        origin,
    })
}

/// Bring the log into line with how many of each event's repetitions
/// `group`'s bridge rows account for, but for event `except`, whose own
/// delivery does.
async fn settle(
    database: &Database,
    matcher: &mut Matcher<'_>,
    group: &Group,
    except: Option<i32>,
) -> Result<()> {
    let (claims, allocation) = matcher.allocation(group).await?;

    for claim in claims {
        if Some(claim.source_id) == except {
            continue;
        }

        let entry = participation_ledger::load(claim.source_id).await?;
        let matched = allocation.get(&claim.source_id).copied().unwrap_or(0);
        let reconciliation = participation_ledger::rematch(&entry, claim.repetitions, matched);

        apply(
            database,
            claim.source_id,
            &entry,
            &reconciliation,
            participation_ledger::Cause::Coverage,
        )
        .await?;
    }

    Ok(())
}

/// Make the change `reconciliation` asks of the log for orrery's event
/// `source_id`, which held `entry`, and record it in the ledger.
async fn apply(
    database: &Database,
    source_id: i32,
    entry: &participation_ledger::Entry,
    reconciliation: &participation_ledger::Reconciliation,
    cause: participation_ledger::Cause,
) -> Result<()> {
    if !reconciliation.is_change(entry) {
        return Ok(());
    }

    // Outside the ledger's transaction, which holds the cache's write lock;
    // noting a participant twice is harmless.
    if let Some((row, _)) = &reconciliation.append {
        note_participant(row).await?;
    }

    let recording = participation_ledger::record(source_id, reconciliation, cause)
        .await
        .with_context(|| format!("recording participation event {source_id}"))?;

    if let Some((row, copies)) = &reconciliation.append {
        database
            .participation
            .insert_all(vec![row.clone(); *copies as usize])
            .await
            .with_context(|| format!("logging participation event {source_id}"))?;
    }

    recording
        .commit()
        .await
        .with_context(|| format!("recording participation event {source_id}"))?;

    if let Some((row, _)) = &reconciliation.append {
        announce_participation(row).await;
    }

    report(source_id, reconciliation);

    Ok(())
}

fn report(source_id: i32, reconciliation: &participation_ledger::Reconciliation) {
    if let Some((_, copies)) = &reconciliation.append {
        println!("Logged {copies} repetitions of participation event {source_id}");
    }

    if let Some((_, copies, reason)) = &reconciliation.retract {
        println!(
            "Queued {copies} repetitions of participation event {source_id} for retraction: {}",
            reason.describe()
        );
    }
}

/// Watermark: the mutable `activity`, so a delivery is not an event and
/// rows are claimed through [`ledger::claim`] before being logged.
pub async fn bookmark_synchronize(database: Arc<Database>, cancellation_token: CancellationToken) {
    loop {
        // Check for cancellation at start of loop
        if cancellation_token.is_cancelled() {
            println!("Bookmark sync cancelled, exiting gracefully");
            return;
        }
        let last = get_sync_bookmark(&database, "bookmark-sync-bookmark")
            .await
            .unwrap_or_else(|_| String::from("1900-01-01T00:00:00Z"));
        let last_id = get_sync_last_id(&database, "bookmark-sync-last-id")
            .await
            .unwrap_or_else(|_| 0);

        println!("Syncing bookmarks since {} with last_id {}", last, last_id);

        let sync_token = env!("SYNC_TOKEN");
        let client = crate::http::client();

        let bookmarks: Vec<BookmarkData> = match client
            .get("https://scistarter.org/staff/sync/bookmarks")
            .bearer_auth(sync_token)
            .query(&[("since", &last), ("last_id", &last_id.to_string())])
            .send()
            .await
        {
            Ok(response) => match response.error_for_status() {
                Ok(resp) => {
                    let response_text = match resp.text().await {
                        Ok(text) => text,
                        Err(e) => {
                            eprintln!("Failed to read response body: {}", e);
                            sleep(Duration::from_secs(60)).await;
                            continue;
                        }
                    };

                    match serde_json::from_str(&response_text) {
                        Ok(events) => events,
                        Err(e) => {
                            eprintln!("JSON parsing error: {}", e);
                            eprintln!("Response body: {}", response_text);
                            sleep(Duration::from_secs(60)).await;
                            continue;
                        }
                    }
                }
                Err(e) => {
                    eprintln!("HTTP error: {}", e);
                    sleep(Duration::from_secs(60)).await;
                    continue;
                }
            },
            Err(e) => {
                eprintln!("Request error: {}", e);
                sleep(Duration::from_secs(60)).await;
                continue;
            }
        };

        let got_bookmarks = bookmarks.len();

        if got_bookmarks == 0 {
            println!("No new bookmarks to sync");
        } else {
            let mut bookmark = last.clone();
            let mut bookmark_id = last_id;

            for bm in bookmarks {
                // Pages on the mutable `activity`, exactly as joins do, so the
                // same bookmark arrives again every time it is touched.
                let first_delivery = match ledger::claim(Feed::Bookmarks, bm.id.into()).await {
                    Ok(claimed) => claimed,
                    Err(e) => {
                        eprintln!("Failed to claim bookmark {}: {}", bm.id, e);
                        continue;
                    }
                };

                if first_delivery {
                    if let Err(e) = insert_bookmark(&database, &bm).await {
                        eprintln!("Failed to insert bookmark {}: {}", bm.id, e);
                        ledger::release(Feed::Bookmarks, bm.id.into()).await;
                        continue;
                    }

                    println!("Inserted bookmark {}", bm.id);
                }

                if bm.activity > bookmark || (bm.activity == bookmark && bm.id > bookmark_id) {
                    bookmark = bm.activity.clone();
                    bookmark_id = bm.id;
                }
            }

            set_sync_bookmark(&database, "bookmark-sync-bookmark", &bookmark)
                .await
                .expect("Failed to save sync bookmark");
            set_sync_last_id(&database, "bookmark-sync-last-id", bookmark_id)
                .await
                .expect("Failed to save sync last_id");
        }

        let sleep_duration = if got_bookmarks == 500 {
            Duration::from_secs(60)
        } else {
            Duration::from_secs(60 * 60)
        };

        // Use cancellation-aware sleep
        tokio::select! {
            _ = sleep(sleep_duration) => {}
            _ = cancellation_token.cancelled() => {
                println!("Bookmark sync cancelled during sleep, exiting gracefully");
                return;
            }
        }
    }
}

/// Watermark: the mutable `activity`, so a delivery is not an event and
/// rows are claimed through [`ledger::claim`] before being logged.
pub async fn join_synchronize(database: Arc<Database>, cancellation_token: CancellationToken) {
    loop {
        // Check for cancellation at start of loop
        if cancellation_token.is_cancelled() {
            println!("Join sync cancelled, exiting gracefully");
            return;
        }
        let last = get_sync_bookmark(&database, "join-sync-bookmark")
            .await
            .unwrap_or_else(|_| String::from("1900-01-01T00:00:00Z"));
        let last_id = get_sync_last_id(&database, "join-sync-last-id")
            .await
            .unwrap_or_else(|_| 0);

        println!("Syncing joins since {} with last_id {}", last, last_id);

        let sync_token = env!("SYNC_TOKEN");
        let client = crate::http::client();

        let joins: Vec<JoinData> = match client
            .get("https://scistarter.org/staff/sync/joins")
            .bearer_auth(sync_token)
            .query(&[("since", &last), ("last_id", &last_id.to_string())])
            .send()
            .await
        {
            Ok(response) => match response.error_for_status() {
                Ok(resp) => {
                    let response_text = match resp.text().await {
                        Ok(text) => text,
                        Err(e) => {
                            eprintln!("Failed to read response body: {}", e);
                            sleep(Duration::from_secs(60)).await;
                            continue;
                        }
                    };

                    match serde_json::from_str(&response_text) {
                        Ok(events) => events,
                        Err(e) => {
                            eprintln!("JSON parsing error: {}", e);
                            eprintln!("Response body: {}", response_text);
                            sleep(Duration::from_secs(60)).await;
                            continue;
                        }
                    }
                }
                Err(e) => {
                    eprintln!("HTTP error: {}", e);
                    sleep(Duration::from_secs(60)).await;
                    continue;
                }
            },
            Err(e) => {
                eprintln!("Request error: {}", e);
                sleep(Duration::from_secs(60)).await;
                continue;
            }
        };

        let got_joins = joins.len();

        if got_joins == 0 {
            println!("No new joins to sync");
        } else {
            let mut bookmark = last.clone();
            let mut bookmark_id = last_id;

            for join in joins {
                // This feed pages on `activity`, which orrery mutates, so the
                // same join arrives again every time it is touched. Only the
                // first delivery is an event; see `ledger::claim`.
                let first_delivery = match join.kind {
                    0 | 1 => match ledger::claim(Feed::Joins, join.id.into()).await {
                        Ok(claimed) => claimed,
                        Err(e) => {
                            eprintln!("Failed to claim join {}: {}", join.id, e);
                            // The watermark must not move past a row we have
                            // not decided about, or the event is lost.
                            continue;
                        }
                    },
                    _ => {
                        println!("Skipping join {} with kind {}", join.id, join.kind);
                        false
                    }
                };

                if first_delivery {
                    let written = match join.kind {
                        0 => insert_join_as_clickthrough(&database, &join)
                            .await
                            .inspect(|()| println!("Inserted join {} as clickthrough", join.id)),
                        _ => match insert_join_as_clickthrough(&database, &join).await {
                            Ok(()) => insert_join(&database, &join).await.inspect(|()| {
                                println!("Inserted join {} as both clickthrough and join", join.id)
                            }),
                            Err(e) => Err(e),
                        },
                    };

                    if let Err(e) = written {
                        eprintln!("Failed to insert join {}: {}", join.id, e);
                        // Hand the row back so the retry logs it rather than
                        // mistaking it for a delivery it has already seen.
                        ledger::release(Feed::Joins, join.id.into()).await;
                        continue;
                    }
                }

                // Reached for a logged event, a re-delivery and a kind we do
                // not log alike: all three are finished with, and holding the
                // watermark back for any of them stalls the feed.
                if join.activity > bookmark || (join.activity == bookmark && join.id > bookmark_id)
                {
                    bookmark = join.activity.clone();
                    bookmark_id = join.id;
                }
            }

            set_sync_bookmark(&database, "join-sync-bookmark", &bookmark)
                .await
                .expect("Failed to save sync bookmark");
            set_sync_last_id(&database, "join-sync-last-id", bookmark_id)
                .await
                .expect("Failed to save sync last_id");
        }

        let sleep_duration = if got_joins == 500 {
            Duration::from_secs(60)
        } else {
            Duration::from_secs(60 * 60)
        };

        // Use cancellation-aware sleep
        tokio::select! {
            _ = sleep(sleep_duration) => {}
            _ = cancellation_token.cancelled() => {
                println!("Join sync cancelled during sleep, exiting gracefully");
                return;
            }
        }
    }
}

/// Watermark: the immutable `when`, so every delivery is a new event.
pub async fn rating_synchronize(database: Arc<Database>, cancellation_token: CancellationToken) {
    loop {
        // Check for cancellation at start of loop
        if cancellation_token.is_cancelled() {
            println!("Rating sync cancelled, exiting gracefully");
            return;
        }
        let last = get_sync_bookmark(&database, "rating-sync-bookmark")
            .await
            .unwrap_or_else(|_| String::from("1900-01-01T00:00:00Z"));
        let last_id = get_sync_last_id(&database, "rating-sync-last-id")
            .await
            .unwrap_or(0);

        println!("Syncing ratings since {} with last_id {}", last, last_id);

        let sync_token = env!("SYNC_TOKEN");
        let client = crate::http::client();

        let ratings: Vec<RatingData> = match client
            .get("https://scistarter.org/staff/sync/ratings")
            .bearer_auth(sync_token)
            .query(&[("since", &last), ("last_id", &last_id.to_string())])
            .send()
            .await
        {
            Ok(response) => match response.error_for_status() {
                Ok(resp) => {
                    let response_text = match resp.text().await {
                        Ok(text) => text,
                        Err(e) => {
                            eprintln!("Failed to read response body: {}", e);
                            sleep(Duration::from_secs(60)).await;
                            continue;
                        }
                    };

                    match serde_json::from_str(&response_text) {
                        Ok(events) => events,
                        Err(e) => {
                            eprintln!("JSON parsing error: {}", e);
                            eprintln!("Response body: {}", response_text);
                            sleep(Duration::from_secs(60)).await;
                            continue;
                        }
                    }
                }
                Err(e) => {
                    eprintln!("HTTP error: {}", e);
                    sleep(Duration::from_secs(60)).await;
                    continue;
                }
            },
            Err(e) => {
                eprintln!("Request error: {}", e);
                sleep(Duration::from_secs(60)).await;
                continue;
            }
        };

        let got_ratings = ratings.len();

        if got_ratings == 0 {
            println!("No new ratings to sync");
        } else {
            let mut bookmark = last.clone();
            let mut bookmark_id = last_id;

            for rating in ratings {
                if let Err(e) = insert_rating(&rating).await {
                    eprintln!("Failed to insert rating: {}", e);
                    continue;
                }

                if rating.when > bookmark || (rating.when == bookmark && rating.id > bookmark_id) {
                    bookmark = rating.when.clone();
                    bookmark_id = rating.id;
                }
            }

            set_sync_bookmark(&database, "rating-sync-bookmark", &bookmark)
                .await
                .expect("Failed to save sync bookmark");
            set_sync_last_id(&database, "rating-sync-last-id", bookmark_id)
                .await
                .expect("Failed to save sync last_id");
        }

        let sleep_duration = if got_ratings == 500 {
            Duration::from_secs(60)
        } else {
            Duration::from_secs(60 * 60)
        };

        // Use cancellation-aware sleep
        tokio::select! {
            _ = sleep(sleep_duration) => {}
            _ = cancellation_token.cancelled() => {
                println!("Rating sync cancelled during sleep, exiting gracefully");
                return;
            }
        }
    }
}

/// Watermark: the immutable `when`, so every delivery is a new event.
pub async fn review_synchronize(database: Arc<Database>, cancellation_token: CancellationToken) {
    loop {
        // Check for cancellation at start of loop
        if cancellation_token.is_cancelled() {
            println!("Review sync cancelled, exiting gracefully");
            return;
        }
        let last = get_sync_bookmark(&database, "review-sync-bookmark")
            .await
            .unwrap_or_else(|_| String::from("1900-01-01T00:00:00Z"));
        let last_id = get_sync_last_id(&database, "review-sync-last-id")
            .await
            .unwrap_or(0);

        println!("Syncing reviews since {} with last_id {}", last, last_id);

        let sync_token = env!("SYNC_TOKEN");
        let client = crate::http::client();

        let reviews: Vec<ReviewData> = match client
            .get("https://scistarter.org/staff/sync/reviews")
            .bearer_auth(sync_token)
            .query(&[("since", &last), ("last_id", &last_id.to_string())])
            .send()
            .await
        {
            Ok(response) => match response.error_for_status() {
                Ok(resp) => {
                    let response_text = match resp.text().await {
                        Ok(text) => text,
                        Err(e) => {
                            eprintln!("Failed to read response body: {}", e);
                            sleep(Duration::from_secs(60)).await;
                            continue;
                        }
                    };

                    match serde_json::from_str(&response_text) {
                        Ok(events) => events,
                        Err(e) => {
                            eprintln!("JSON parsing error: {}", e);
                            eprintln!("Response body: {}", response_text);
                            sleep(Duration::from_secs(60)).await;
                            continue;
                        }
                    }
                }
                Err(e) => {
                    eprintln!("HTTP error: {}", e);
                    sleep(Duration::from_secs(60)).await;
                    continue;
                }
            },
            Err(e) => {
                eprintln!("Request error: {}", e);
                sleep(Duration::from_secs(60)).await;
                continue;
            }
        };

        let got_reviews = reviews.len();

        if got_reviews == 0 {
            println!("No new reviews to sync");
        } else {
            let mut bookmark = last.clone();
            let mut bookmark_id = last_id;

            for review in reviews {
                if let Err(e) = insert_review(&review).await {
                    eprintln!("Failed to insert review: {}", e);
                    continue;
                }

                if review.when > bookmark || (review.when == bookmark && review.id > bookmark_id) {
                    bookmark = review.when.clone();
                    bookmark_id = review.id;
                }
            }

            set_sync_bookmark(&database, "review-sync-bookmark", &bookmark)
                .await
                .expect("Failed to save sync bookmark");
            set_sync_last_id(&database, "review-sync-last-id", bookmark_id)
                .await
                .expect("Failed to save sync last_id");
        }

        let sleep_duration = if got_reviews == 500 {
            Duration::from_secs(60)
        } else {
            Duration::from_secs(60 * 60)
        };

        // Use cancellation-aware sleep
        tokio::select! {
            _ = sleep(sleep_duration) => {}
            _ = cancellation_token.cancelled() => {
                println!("Review sync cancelled during sleep, exiting gracefully");
                return;
            }
        }
    }
}

/// Note that the row's account has participated in the row's project. A
/// synced row is not announced as a first contribution: orrery, which
/// recorded it, has already sent that mail.
async fn note_participant(row: &ParticipationRow) -> Result<()> {
    log_service::cache::note_participation(row).await?;

    Ok(())
}

/// Tell the row's account, if it is online, that its participation arrived.
async fn announce_participation(row: &ParticipationRow) {
    if let Some(user_id) = row
        .user_id
        .as_deref()
        .and_then(|user_id| user_id.parse::<ulid::Ulid>().ok())
    {
        let _ = common::channel::send_to_user(
            user_id,
            "completion",
            common::channel::Event::new("project_participation", &row.entity_id),
        )
        .await;
    }
}

async fn insert_bookmark(database: &Database, bookmark: &BookmarkData) -> Result<()> {
    use log_service::database::tables::BookmarkRow;

    let row = BookmarkRow {
        when: bookmark.when.clone(),
        entity_id: bookmark.entity_ulid.clone(),
        user_id: bookmark.user_ulid.clone(),
        active: bookmark.active,
        activity: bookmark.activity.clone(),
        contacted: bookmark.contacted.clone(),
    };

    database.bookmark.insert(row).await?;
    Ok(())
}

async fn insert_rating(rating: &RatingData) -> Result<()> {
    // Anonymous orrery ratings have no user; give each a distinct synthetic id so
    // they count once (via amount > 0) and never match an authenticated user's like.
    let user_id = rating
        .user_ulid
        .clone()
        .unwrap_or_else(|| format!("anon:{}", rating.id));
    let amount = rating.amount as i64;

    sqlx::query!(
        r#"INSERT INTO project_ratings_cache (project_id, user_id, amount, "when")
           VALUES (?, ?, ?, ?)
           ON CONFLICT (project_id, user_id)
           DO UPDATE SET amount = excluded.amount, "when" = excluded."when""#,
        rating.entity_ulid,
        user_id,
        amount,
        rating.when,
    )
    .execute(common::shared::db())
    .await?;

    Ok(())
}

async fn insert_review(review: &ReviewData) -> Result<()> {
    let private: i64 = if review.private { 1 } else { 0 };
    let checked: i64 = if review.checked { 1 } else { 0 };

    sqlx::query!(
        r#"INSERT INTO project_reviews_cache (project_id, user_id, text, private, checked, "when")
           VALUES (?, ?, ?, ?, ?, ?)
           ON CONFLICT (project_id, user_id)
           DO UPDATE SET text = excluded.text, private = excluded.private,
               checked = excluded.checked, "when" = excluded."when""#,
        review.entity_ulid,
        review.user_ulid,
        review.text,
        private,
        checked,
        review.when,
    )
    .execute(common::shared::db())
    .await?;

    Ok(())
}

async fn insert_join(database: &Database, join: &JoinData) -> Result<()> {
    use log_service::database::tables::JoinRow;

    let row = JoinRow {
        when: join.when.clone(),
        entity_id: join.entity_ulid.clone(),
        user_id: join.user_ulid.clone(),
        active: join.active,
        consented: join.consented.clone(),
        contacted: join.contacted.clone(),
        explicit: join.explicit,
        notified: join.notified,
        activity: join.activity.clone(),
        reason: join.reason.clone(),
    };

    database.join_table.insert(row).await?;
    Ok(())
}

async fn insert_join_as_clickthrough(database: &Database, join: &JoinData) -> Result<()> {
    use log_service::database::tables::ClickthroughRow;

    let row = ClickthroughRow {
        when: join.when.clone(),
        ip_address: "0.0.0.0".to_string(),
        device_id: "sync".to_string(),
        interaction_id: "sync".to_string(),
        user_id: Some(join.user_ulid.clone()),
        from_path: format!("/{}", join.slug),
        to_url: join
            .url
            .clone()
            .unwrap_or_else(|| format!("entity/{}", join.entity_ulid)),
        link_type: common::message::project_stats::ORRERY_VISIT_LINK_TYPE.to_string(),
        program_id: Some(join.entity_ulid.clone()),
        geolocation: r#"{"type":"Point","coordinates":[0,0]}"#.to_string(),
        // Orrery's joins feed says nothing of the request that made them.
        request: None,
    };

    database.clickthroughs.insert(row).await?;
    Ok(())
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ActsOfScienceData {
    pub id: i32,
    pub when: String,
    pub email: String,
    pub country: String,
    pub newsletter: i16,
    pub name: String,
    pub contributions: i32,
    pub act: String,
    pub organization: String,
    pub num_others: i32,
    pub others: String,
    pub project: String,
    pub notes: String,
    pub source: i16,
    pub accepted: bool,
    pub display: Option<bool>,
    pub featured: Option<bool>,
    pub sampled: Option<bool>,
    pub entity_processed: bool,
    pub user_ulid: Option<String>,
    pub entity_ulid: Option<String>,
}

/// Watermark: the immutable `when`, so every delivery is a new event.
pub async fn acts_of_science_synchronize(
    database: Arc<Database>,
    cancellation_token: CancellationToken,
) {
    loop {
        if cancellation_token.is_cancelled() {
            println!("Acts of science sync cancelled, exiting gracefully");
            return;
        }

        let last = get_sync_bookmark(&database, "acts-sync-bookmark")
            .await
            .unwrap_or_else(|_| String::from("1900-01-01T00:00:00Z"));
        let last_id = get_sync_last_id(&database, "acts-sync-last-id")
            .await
            .unwrap_or_else(|_| 0);

        println!(
            "Syncing acts of science since {} with last_id {}",
            last, last_id
        );

        let sync_token = env!("SYNC_TOKEN");
        let client = crate::http::client();

        let acts: Vec<ActsOfScienceData> = match client
            .get("https://scistarter.org/staff/sync/acts_of_science")
            .bearer_auth(sync_token)
            .query(&[("since", &last), ("last_id", &last_id.to_string())])
            .send()
            .await
        {
            Ok(response) => match response.error_for_status() {
                Ok(resp) => {
                    let response_text = match resp.text().await {
                        Ok(text) => text,
                        Err(e) => {
                            eprintln!("Failed to read response body: {}", e);
                            sleep(Duration::from_secs(60)).await;
                            continue;
                        }
                    };

                    match serde_json::from_str(&response_text) {
                        Ok(events) => events,
                        Err(e) => {
                            eprintln!("JSON parsing error: {}", e);
                            eprintln!("Response body: {}", response_text);
                            sleep(Duration::from_secs(60)).await;
                            continue;
                        }
                    }
                }
                Err(e) => {
                    eprintln!("HTTP error: {}", e);
                    sleep(Duration::from_secs(60)).await;
                    continue;
                }
            },
            Err(e) => {
                eprintln!("Request error: {}", e);
                sleep(Duration::from_secs(60)).await;
                continue;
            }
        };

        let got_acts = acts.len();

        if got_acts == 0 {
            println!("No new acts of science to sync");
        } else {
            let mut bookmark = last.clone();
            let mut bookmark_id = last_id;

            for act in acts {
                if let Err(e) = insert_act_of_science(&act).await {
                    eprintln!("Failed to insert act of science: {}", e);
                    continue;
                }

                if act.when > bookmark || (act.when == bookmark && act.id > bookmark_id) {
                    bookmark = act.when.clone();
                    bookmark_id = act.id;
                }

                println!("Inserted act of science {}", act.id);
            }

            set_sync_bookmark(&database, "acts-sync-bookmark", &bookmark)
                .await
                .expect("Failed to save sync bookmark");
            set_sync_last_id(&database, "acts-sync-last-id", bookmark_id)
                .await
                .expect("Failed to save sync last_id");
        }

        let sleep_duration = if got_acts == 500 {
            Duration::from_secs(60)
        } else {
            Duration::from_secs(60 * 60)
        };

        tokio::select! {
            _ = sleep(sleep_duration) => {}
            _ = cancellation_token.cancelled() => {
                println!("Acts of science sync cancelled during sleep, exiting gracefully");
                return;
            }
        }
    }
}

async fn insert_act_of_science(act: &ActsOfScienceData) -> Result<()> {
    let act_id = ulid::Ulid::new().to_string();
    let newsletter = act.newsletter as i32;
    let contributions = act.contributions as i64;
    let num_others = act.num_others as i64;
    let source = act.source as i32;
    let accepted = act.accepted as i32;
    let entity_slug = act.entity_ulid.as_deref();

    let display = act.display.unwrap_or(true) as i32;
    let featured = act.featured.unwrap_or(false) as i32;
    let sampled = act.sampled.unwrap_or(false) as i32;

    sqlx::query!(
        r#"INSERT OR IGNORE INTO acts_of_science
           (act_id, user_id, created_at, email, country, newsletter, name,
            contributions, act, organization, num_others, others, project,
            notes, source, entity_slug, accepted, display, featured, sampled)
           VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)"#,
        act_id,
        act.user_ulid,
        act.when,
        act.email,
        act.country,
        newsletter,
        act.name,
        contributions,
        act.act,
        act.organization,
        num_others,
        act.others,
        act.project,
        act.notes,
        source,
        entity_slug,
        accepted,
        display,
        featured,
        sampled,
    )
    .execute(common::shared::db())
    .await?;

    Ok(())
}

/// One exchange event as orrery's `/staff/sync/exchange_events` sends it.
#[derive(Debug, Clone, Deserialize)]
pub struct ExchangeEventData {
    pub id: i32,
    pub exchange: String,
    pub when: String,
    pub device_id: String,
    pub interaction_id: String,
    pub who: Option<String>,
    pub page: String,
    pub page_id: Option<String>,
    pub action: String,
    pub extra: String,
}

/// The size of a page of exchange events, as orrery sends them.
const EXCHANGE_EVENT_PAGE: usize = 1000;

/// Carry orrery's exchange events into `exchange_events`, where hydra's own
/// are recorded, so an exchange's data page reads the same history on either
/// side of the cutover.
///
/// Watermark: orrery's id, which only ever grows, so every delivery is a new
/// event. Each keeps an id derived from orrery's, which no event hydra
/// records can share.
///
/// An event recorded before orrery kept analytics ids has empty ones here
/// too, and is left out of visits and visitors: most of them were anonymous,
/// with no session cookie to count by instead. See `get_engagement_stats`.
pub async fn exchange_event_synchronize(
    database: Arc<Database>,
    cancellation_token: CancellationToken,
) {
    use log_service::database::tables::ExchangeEventRow;

    loop {
        if cancellation_token.is_cancelled() {
            println!("Exchange event sync cancelled, exiting gracefully");
            return;
        }

        let last_id = get_sync_last_id(&database, "exchange-event-sync-last-id")
            .await
            .unwrap_or(0);

        let client = crate::http::client();

        let events: Vec<ExchangeEventData> = match client
            .get("https://scistarter.org/staff/sync/exchange_events")
            .bearer_auth(env!("SYNC_TOKEN"))
            .query(&[("after", last_id.to_string())])
            .send()
            .await
        {
            Ok(response) => match response.error_for_status() {
                Ok(resp) => match resp.text().await {
                    Ok(text) => match serde_json::from_str(&text) {
                        Ok(events) => events,
                        Err(e) => {
                            eprintln!("Exchange events JSON parsing error: {}", e);
                            sleep(Duration::from_secs(60)).await;
                            continue;
                        }
                    },
                    Err(e) => {
                        eprintln!("Failed to read exchange events body: {}", e);
                        sleep(Duration::from_secs(60)).await;
                        continue;
                    }
                },
                Err(e) => {
                    eprintln!("Exchange events HTTP error: {}", e);
                    sleep(Duration::from_secs(60)).await;
                    continue;
                }
            },
            Err(e) => {
                eprintln!("Exchange events request error: {}", e);
                sleep(Duration::from_secs(60)).await;
                continue;
            }
        };

        let got_events = events.len();
        let mut bookmark_id = last_id;

        for event in events {
            let when = match common::timestring::TimeString::try_from(event.when.clone()) {
                Ok(when) => when.to_string(),
                Err(e) => {
                    eprintln!("Exchange event {} has an unreadable time: {}", event.id, e);
                    break;
                }
            };

            let row = ExchangeEventRow {
                when,
                event_id: ulid::Ulid::from_parts(0, event.id as u128).to_string(),
                exchange_id: event.exchange,
                device_id: event.device_id,
                interaction_id: event.interaction_id,
                user_id: event.who,
                page: event.page,
                page_id: event.page_id,
                action: event.action,
                extra: (!event.extra.is_empty()).then_some(event.extra),
            };

            if let Err(e) = database.exchange_events.insert(row).await {
                eprintln!("Failed to insert exchange event {}: {}", event.id, e);
                break;
            }

            bookmark_id = event.id;
        }

        if bookmark_id != last_id {
            set_sync_last_id(&database, "exchange-event-sync-last-id", bookmark_id)
                .await
                .expect("Failed to save exchange event sync last_id");
        }

        // A full page means more are waiting; otherwise check back hourly.
        let sleep_duration = if got_events == EXCHANGE_EVENT_PAGE {
            Duration::from_secs(5)
        } else {
            Duration::from_secs(60 * 60)
        };

        tokio::select! {
            _ = sleep(sleep_duration) => {}
            _ = cancellation_token.cancelled() => {
                println!("Exchange event sync cancelled during sleep, exiting gracefully");
                return;
            }
        }
    }
}

/// One page of an orrery sync feed, `/staff/sync/<feed>`. A failure is
/// logged and answered with None, and the caller waits and asks again.
async fn fetch_orrery_feed<T: serde::de::DeserializeOwned>(
    feed: &str,
    query: &[(&str, String)],
) -> Option<Vec<T>> {
    let response = crate::http::client()
        .get(format!("https://scistarter.org/staff/sync/{feed}"))
        .bearer_auth(env!("SYNC_TOKEN"))
        .query(query)
        .send()
        .await
        .and_then(|response| response.error_for_status());

    let text = match response {
        Ok(response) => response.text().await,
        Err(e) => Err(e),
    };

    let text = match text {
        Ok(text) => text,
        Err(e) => {
            eprintln!("Fetching orrery's {feed} feed failed: {e}");
            return None;
        }
    };

    match serde_json::from_str(&text) {
        Ok(page) => Some(page),
        Err(e) => {
            eprintln!("Orrery's {feed} feed sent what could not be read: {e}");
            None
        }
    }
}

/// A row of one of orrery's sync feeds that pages by a watermark and an
/// id: rows come in (watermark, id) order, and the next page starts just past
/// the last row taken.
trait OrreryFeedRow: serde::de::DeserializeOwned + Send {
    /// The feed, `/staff/sync/<FEED>`.
    const FEED: &'static str;
    /// The sync's name, as its log lines give it.
    const NAME: &'static str;
    /// The sync bookmarks the cursor is kept under.
    const BOOKMARK: &'static str;
    const LAST_ID: &'static str;
    /// The watermark to start from before anything has been taken.
    const START: &'static str;
    /// How many rows orrery sends a page; a full page means more wait.
    const PAGE: usize;

    /// The (watermark, id) cursor the row leaves.
    fn cursor(&self) -> (String, i32);

    /// Keep the row. Storing a row again must change nothing: a row that
    /// fails holds the cursor back and is delivered again, and so is every
    /// row of a page the importer stopped partway through, since the cursor
    /// is saved only once the page is stored.
    fn store(&self, database: &Database) -> impl std::future::Future<Output = Result<()>> + Send;
}

/// Carry one of orrery's feeds in, page by page, until cancelled.
async fn synchronize_orrery_feed<T: OrreryFeedRow>(
    database: Arc<Database>,
    cancellation_token: CancellationToken,
) {
    loop {
        if cancellation_token.is_cancelled() {
            println!("{} sync cancelled, exiting gracefully", T::NAME);
            return;
        }

        let (since, last_id) = feed_cursor::<T>(&database).await;

        let page = fetch_orrery_feed::<T>(
            T::FEED,
            &[("since", since.clone()), ("last_id", last_id.to_string())],
        )
        .await;

        let sleep_duration = match page {
            // Try again in a minute.
            None => Duration::from_secs(60),
            Some(page) => {
                let full = page.len() == T::PAGE;

                match store_orrery_feed_page(&database, page).await {
                    // A full page means more are waiting; otherwise check
                    // back hourly.
                    Ok(()) if full => Duration::from_secs(5),
                    Ok(()) => Duration::from_secs(60 * 60),
                    Err(e) => {
                        eprintln!("{} sync: {e}", T::NAME);
                        Duration::from_secs(60)
                    }
                }
            }
        };

        tokio::select! {
            _ = sleep(sleep_duration) => {}
            _ = cancellation_token.cancelled() => {
                println!("{} sync cancelled during sleep, exiting gracefully", T::NAME);
                return;
            }
        }
    }
}

/// Where a feed's next page starts: just past the last row taken, or at the
/// feed's own `START` before anything has been taken.
async fn feed_cursor<T: OrreryFeedRow>(database: &Database) -> (String, i32) {
    let since = get_sync_entry(database, T::BOOKMARK)
        .await
        .ok()
        .flatten()
        .unwrap_or_else(|| String::from(T::START));
    let last_id = get_sync_last_id(database, T::LAST_ID).await.unwrap_or(0);
    (since, last_id)
}

/// Store a page of a feed, then move the cursor up to the last row stored.
/// Stopping at a row that fails keeps the cursor short of it, and it comes
/// again.
async fn store_orrery_feed_page<T: OrreryFeedRow>(database: &Database, page: Vec<T>) -> Result<()> {
    let mut stored = None;
    let mut failure = None;

    for row in page {
        let cursor = row.cursor();

        if let Err(e) = row.store(database).await {
            failure = Some(e.context(format!("storing row {}", cursor.1)));
            break;
        }

        stored = Some(cursor);
    }

    if let Some((since, id)) = stored {
        set_sync_bookmark(database, T::BOOKMARK, &since).await?;
        set_sync_last_id(database, T::LAST_ID, id).await?;
    }

    failure.map_or(Ok(()), Err)
}

/// One of orrery's counting windows of clicks on a project's Visit button,
/// as `/staff/sync/join_clicks` sends it.
#[derive(Debug, Deserialize)]
pub struct VisitClicksData {
    pub id: i32,
    pub entity_ulid: String,
    pub as_of: String,
    pub count: i32,
}

/// Carry orrery's Visit click counts into `orrery_visit_clicks`, the record
/// of visits from before hydra counted each one itself.
///
/// Watermark: `as_of`, which orrery moves on every click, so a window still
/// counting is delivered again each time it grows, and replaces the copy
/// held before. Once orrery stops serving, the counts stand as they last
/// were.
impl OrreryFeedRow for VisitClicksData {
    const FEED: &'static str = "join_clicks";
    const NAME: &'static str = "Visit click";
    const BOOKMARK: &'static str = "visit-click-sync-bookmark";
    const LAST_ID: &'static str = "visit-click-sync-last-id";
    const START: &'static str = "1900-01-01T00:00:00Z";
    const PAGE: usize = 500;

    fn cursor(&self) -> (String, i32) {
        (self.as_of.clone(), self.id)
    }

    async fn store(&self, _database: &Database) -> Result<()> {
        sqlx::query!(
            r#"INSERT INTO orrery_visit_clicks (window_id, project_id, as_of, clicks)
               VALUES (?, ?, ?, ?)
               ON CONFLICT (window_id)
               DO UPDATE SET project_id = excluded.project_id, as_of = excluded.as_of,
                             clicks = excluded.clicks"#,
            self.id,
            self.entity_ulid,
            self.as_of,
            self.count,
        )
        .execute(common::shared::db())
        .await?;

        Ok(())
    }
}

pub async fn visit_click_synchronize(
    database: Arc<Database>,
    cancellation_token: CancellationToken,
) {
    synchronize_orrery_feed::<VisitClicksData>(database, cancellation_token).await
}

/// One project's views on one UTC day, as `/staff/sync/project_views` sends
/// it. Orrery serves a day only once it can no longer change.
#[derive(Debug, Deserialize)]
pub struct ProjectViewsData {
    pub entity_id: i32,
    pub entity_ulid: String,
    pub day: String,
    pub views: i64,
}

/// Carry orrery's daily view counts into `orrery_project_views`, the record
/// of views from before hydra counted them itself.
///
/// Watermark: `day`. A day orrery sends again replaces the copy held before.
impl OrreryFeedRow for ProjectViewsData {
    const FEED: &'static str = "project_views";
    const NAME: &'static str = "Project view";
    const BOOKMARK: &'static str = "project-view-sync-day";
    const LAST_ID: &'static str = "project-view-sync-last-id";
    const START: &'static str = "1900-01-01";
    const PAGE: usize = 1000;

    fn cursor(&self) -> (String, i32) {
        (self.day.clone(), self.entity_id)
    }

    async fn store(&self, _database: &Database) -> Result<()> {
        sqlx::query!(
            r#"INSERT INTO orrery_project_views (project_id, day, views)
               VALUES (?, ?, ?)
               ON CONFLICT (project_id, day) DO UPDATE SET views = excluded.views"#,
            self.entity_ulid,
            self.day,
            self.views,
        )
        .execute(common::shared::db())
        .await?;

        Ok(())
    }
}

pub async fn project_view_synchronize(
    database: Arc<Database>,
    cancellation_token: CancellationToken,
) {
    synchronize_orrery_feed::<ProjectViewsData>(database, cancellation_token).await
}

/// A click on one of the share buttons of an entity's page, as
/// `/staff/sync/project_shares` sends it.
#[derive(Debug, Deserialize)]
pub struct ProjectShareData {
    pub id: i32,
    pub when: String,
    pub entity_ulid: String,
    pub platform: String,
}

/// Carry orrery's share clicks into `orrery_shares`, the record of shares
/// from before hydra logged them itself.
///
/// Watermark: `when`, which never changes.
impl OrreryFeedRow for ProjectShareData {
    const FEED: &'static str = "project_shares";
    const NAME: &'static str = "Project share";
    const BOOKMARK: &'static str = "project-share-sync-bookmark";
    const LAST_ID: &'static str = "project-share-sync-last-id";
    const START: &'static str = "1900-01-01T00:00:00Z";
    const PAGE: usize = 500;

    fn cursor(&self) -> (String, i32) {
        (self.when.clone(), self.id)
    }

    async fn store(&self, _database: &Database) -> Result<()> {
        sqlx::query!(
            r#"INSERT INTO orrery_shares (click_id, entity_id, platform, "when")
               VALUES (?, ?, ?, ?)
               ON CONFLICT (click_id) DO UPDATE SET entity_id = excluded.entity_id,
                   platform = excluded.platform, "when" = excluded."when""#,
            self.id,
            self.entity_ulid,
            self.platform,
            self.when,
        )
        .execute(common::shared::db())
        .await?;

        Ok(())
    }
}

pub async fn project_share_synchronize(
    database: Arc<Database>,
    cancellation_token: CancellationToken,
) {
    synchronize_orrery_feed::<ProjectShareData>(database, cancellation_token).await
}

/// A visit to one of orrery's go links, `/go/<slug>`, as
/// `/staff/sync/golinks` sends it.
#[derive(Debug, Deserialize)]
pub struct GolinkData {
    /// The hit's id in orrery's `frontend_countedredirecthit`.
    pub id: i32,
    pub when: String,
    pub slug: String,
    /// Where the link redirects; empty for a link that serves a file.
    pub target: String,
    /// The file a link serves, as orrery stores it; empty for a redirect.
    pub file: String,
    pub user_ulid: Option<String>,
    /// What orrery found the request to be. `None` for a hit orrery
    /// recorded before it classified them, which it sends as
    /// `"unclassified"`.
    #[serde(deserialize_with = "kind_or_unclassified")]
    pub kind: Option<RequestKind>,
    /// What the request said about itself, which orrery sends for every
    /// classified hit and leaves null on the others.
    #[serde(flatten)]
    pub evidence: Option<Evidence>,
}

/// A kind as orrery's feeds send it: the name of a kind, or `"unclassified"`
/// for a hit recorded before there were kinds.
fn kind_or_unclassified<'de, D>(deserializer: D) -> Result<Option<RequestKind>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let name = String::deserialize(deserializer)?;

    if name == "unclassified" {
        return Ok(None);
    }

    name.parse()
        .map(Some)
        .map_err(|_| serde::de::Error::custom(format!("{name:?} is not a kind of request")))
}

impl GolinkData {
    /// The request as orrery found it to be, if it was classified.
    fn request(&self) -> Result<Option<ClassifiedRequest>> {
        match (self.kind, &self.evidence) {
            (None, _) => Ok(None),
            (Some(kind), Some(evidence)) => Ok(Some(ClassifiedRequest {
                kind,
                evidence: evidence.clone(),
            })),
            (Some(kind), None) => Err(anyhow::anyhow!(
                "orrery sent golink hit {} as {kind} with no evidence",
                self.id
            )),
        }
    }

    /// Where the hit led: the link's target, or the file it serves. This is
    /// the destination the frontend's `golink_records` sync gives the link
    /// itself.
    fn destination(&self) -> &str {
        if self.target.is_empty() {
            &self.file
        } else {
            &self.target
        }
    }
}

/// Carry orrery's go-link hits into `clickthroughs`, where hydra logs its
/// own.
///
/// Watermark: `when`, which never changes, so every delivery is a new event.
/// The hit is appended to the log, though, which storing again would do
/// twice, so it is claimed through [`ledger::claim`] before being logged.
impl OrreryFeedRow for GolinkData {
    const FEED: &'static str = "golinks";
    const NAME: &'static str = "Golink";
    const BOOKMARK: &'static str = "golink-sync-bookmark";
    const LAST_ID: &'static str = "golink-sync-last-id";
    const START: &'static str = "1900-01-01T00:00:00Z";
    const PAGE: usize = 500;

    fn cursor(&self) -> (String, i32) {
        (self.when.clone(), self.id)
    }

    async fn store(&self, database: &Database) -> Result<()> {
        use log_service::database::tables::ClickthroughRow;

        let request = self.request()?;

        if !ledger::claim(Feed::Golinks, self.id.into()).await? {
            return Ok(());
        }

        let row = ClickthroughRow {
            when: self.when.clone(),
            ip_address: "0.0.0.0".to_string(),
            device_id: "sync".to_string(),
            interaction_id: "sync".to_string(),
            user_id: self.user_ulid.clone(),
            from_path: format!("/go/{}", self.slug),
            to_url: self.destination().to_string(),
            link_type: "golink".to_string(),
            program_id: None,
            geolocation: r#"{"type":"Point","coordinates":[0,0]}"#.to_string(),
            request,
        };

        if let Err(e) = database.clickthroughs.insert(row).await {
            ledger::release(Feed::Golinks, self.id.into()).await;
            return Err(e.into());
        }

        Ok(())
    }
}

pub async fn golink_synchronize(database: Arc<Database>, cancellation_token: CancellationToken) {
    synchronize_orrery_feed::<GolinkData>(database, cancellation_token).await
}

#[cfg(test)]
mod tests {
    use assert2::check;
    use tempfile::TempDir;

    use super::*;

    #[tokio::test]
    async fn a_feed_starts_at_its_own_start() {
        let dir = TempDir::new().unwrap();
        let database = Database::new(dir.path().to_string_lossy().to_string())
            .await
            .unwrap();

        // A feed paged by day must not be sent a timestamp, which orrery
        // cannot read as a day.
        check!(feed_cursor::<ProjectViewsData>(&database).await == (String::from("1900-01-01"), 0));
        check!(
            feed_cursor::<VisitClicksData>(&database).await
                == (String::from("1900-01-01T00:00:00Z"), 0)
        );
    }

    /// A row of orrery's golinks feed, for a hit recorded before orrery
    /// classified them, with `changes` laid over it.
    fn golink(changes: serde_json::Value) -> serde_json::Value {
        let mut row = serde_json::json!({
            "id": 7,
            "when": "2026-11-30T12:00:00.123456Z",
            "slug": "example",
            "target": "/finder",
            "file": "",
            "user_ulid": null,
            "kind": "unclassified",
            "method": null,
            "user_agent": null,
            "purpose_header": null,
            "purpose": null,
            "sec_fetch_dest": null,
            "sec_fetch_mode": null,
            "sec_fetch_site": null,
            "sec_fetch_user": null,
        });

        for (name, value) in changes.as_object().unwrap() {
            row[name] = value.clone();
        }

        row
    }

    /// The cursor has to carry the id: orrery re-sends every row at the
    /// bookmarked `when` whose id is past the one given.
    #[test]
    fn a_golink_leaves_its_when_and_id_as_the_cursor() {
        let golink: GolinkData = serde_json::from_value(golink(serde_json::json!({}))).unwrap();

        check!(golink.cursor() == (String::from("2026-11-30T12:00:00.123456Z"), 7));
    }

    /// A hit on a link that serves a file led to the file.
    #[test]
    fn a_golink_to_a_file_leads_to_the_file() {
        let golink: GolinkData = serde_json::from_value(golink(serde_json::json!({
            "target": "",
            "file": "uploads/guide.pdf",
        })))
        .unwrap();

        check!(golink.destination() == "uploads/guide.pdf");
    }

    /// Orrery adds to the feed before hydra reads what it adds.
    #[test]
    fn a_golink_row_may_carry_fields_hydra_does_not_read() {
        let golink = serde_json::from_value::<GolinkData>(golink(serde_json::json!({
            "something_new": true,
        })));

        check!(golink.is_ok());
    }

    /// A hit recorded before orrery kept any evidence can't be sorted, and
    /// is logged with no kind, as hydra's own old hits are.
    #[test]
    fn an_unclassified_golink_has_no_kind() {
        let golink: GolinkData = serde_json::from_value(golink(serde_json::json!({}))).unwrap();

        check!(golink.request().unwrap() == None);
    }

    #[test]
    fn a_classified_golink_keeps_its_kind_and_evidence() {
        let golink: GolinkData = serde_json::from_value(golink(serde_json::json!({
            "kind": "prefetch",
            "method": "GET",
            "user_agent": "Mozilla/5.0",
            "purpose_header": "sec-purpose",
            "purpose": "prefetch",
            "sec_fetch_dest": "document",
        })))
        .unwrap();

        let request = golink.request().unwrap().unwrap();

        check!(request.kind == RequestKind::Prefetch);
        check!(request.evidence.purpose_header.as_deref() == Some("sec-purpose"));
        check!(request.evidence.sec_fetch_dest.as_deref() == Some("document"));
        check!(request.evidence.sec_fetch_mode == None);
    }

    /// A blank header is evidence too, and is not the same as no header.
    #[test]
    fn a_blank_header_stays_blank() {
        let golink: GolinkData = serde_json::from_value(golink(serde_json::json!({
            "kind": "automated",
            "method": "GET",
            "user_agent": "",
        })))
        .unwrap();

        let request = golink.request().unwrap().unwrap();

        check!(request.evidence.user_agent.as_deref() == Some(""));
    }

    #[test]
    fn a_kind_hydra_does_not_know_is_refused() {
        let golink = serde_json::from_value::<GolinkData>(golink(serde_json::json!({
            "kind": "teleport",
            "method": "GET",
        })));

        check!(golink.is_err());
    }

    #[tokio::test]
    async fn a_feed_resumes_past_the_last_row_taken() {
        let dir = TempDir::new().unwrap();
        let database = Database::new(dir.path().to_string_lossy().to_string())
            .await
            .unwrap();

        set_sync_bookmark(&database, ProjectViewsData::BOOKMARK, "2026-11-17")
            .await
            .unwrap();
        set_sync_last_id(&database, ProjectViewsData::LAST_ID, 42)
            .await
            .unwrap();

        check!(
            feed_cursor::<ProjectViewsData>(&database).await == (String::from("2026-11-17"), 42)
        );
    }
}
