//! The copy of orrery's "Suggest an edit" suggestions kept until cutover.
//!
//! Suggestions come a page at a time, in the order orrery last changed them
//! (`/staff/sync/suggestions`): one just made, and one staff have since
//! marked handled or written notes on, which overwrites the copy. Orrery
//! holds back the rows changed in the last half minute, which may not have
//! committed yet, so the cursor never passes a row it hasn't sent; copying
//! a row again changes nothing. Deletions are found by comparing every id
//! orrery still has (`/staff/sync/suggestion_ids`).
//!
//! Until orrery serves these it answers 404, which is taken for "nothing
//! yet", not a fault.
//!
//! A copy tells no one of itself: orrery told staff when it was made.

use std::collections::HashSet;
use std::future::Future;
use std::time::Duration;

use anyhow::{Error, anyhow};
use common::{misc, primary::CopyKeeper, shared::db, timestring::TimeString};
use serde::de::DeserializeOwned;
use sqlx::SqlitePool;
use tokio::time::sleep;
use ulid::Ulid;

/// Orrery's page of suggestions holds at most this many.
const PAGE: usize = 50;

/// The pause between rounds, each of which reads to the end of the feed.
const BETWEEN_ROUNDS: Duration = Duration::from_secs(15 * 60);

/// The pause after a round that failed.
const AFTER_FAILURE: Duration = Duration::from_secs(60);

/// The most copies one sweep may delete: this many, or one in
/// [`SWEEP_FRACTION`] of them, whichever is more. Orrery's staff delete a
/// suggestion now and then; a list of ids that would take more is a fault
/// on its side, and is refused, since the copies it took would never be
/// sent again.
const SWEEP_FLOOR: usize = 10;
const SWEEP_FRACTION: usize = 100;

const CURSOR_CHANGED: &str = "suggestion-sync-changed";
const CURSOR_ID: &str = "suggestion-sync-id";

/// One of orrery's suggestions, as `/staff/sync/suggestions` sends it.
#[derive(Debug, Clone, serde::Deserialize)]
pub struct OrrerySuggestion {
    pub id: i32,
    pub kind: String,
    pub about: String,
    pub name: String,
    pub email: String,
    pub title: String,
    pub text: String,
    pub handled: bool,
    pub staff_notes: String,
    /// When it was made.
    pub created: String,
    /// When it last changed in any way, which the feed pages by.
    pub changed: String,
}

/// Where suggestions are copied from. Each answer is `None` while orrery
/// doesn't serve it yet.
pub(crate) trait Feed {
    /// The suggestions changed after `since`, then after `last_id` among
    /// those changed at that moment, oldest first, at most [`PAGE`].
    fn page(
        &self,
        since: jiff::Timestamp,
        last_id: i32,
    ) -> impl Future<Output = Result<Option<Vec<OrrerySuggestion>>, Error>> + Send;

    /// Every suggestion's id.
    fn ids(&self) -> impl Future<Output = Result<Option<Vec<i32>>, Error>> + Send;
}

/// Orrery's sync feed.
struct Orrery {
    client: reqwest::Client,
}

impl Feed for Orrery {
    async fn page(
        &self,
        since: jiff::Timestamp,
        last_id: i32,
    ) -> Result<Option<Vec<OrrerySuggestion>>, Error> {
        let response = self
            .client
            .get("https://scistarter.org/staff/sync/suggestions")
            .bearer_auth(env!("SYNC_TOKEN"))
            .query(&[
                (
                    "since",
                    since.strftime("%Y-%m-%dT%H:%M:%S%.f+00:00").to_string(),
                ),
                ("last_id", last_id.to_string()),
            ])
            .send()
            .await?;
        served(response).await
    }

    async fn ids(&self) -> Result<Option<Vec<i32>>, Error> {
        let response = self
            .client
            .get("https://scistarter.org/staff/sync/suggestion_ids")
            .bearer_auth(env!("SYNC_TOKEN"))
            .send()
            .await?;
        served(response).await
    }
}

/// What orrery answered, or `None` if it doesn't serve the feed yet.
async fn served<T: DeserializeOwned>(response: reqwest::Response) -> Result<Option<T>, Error> {
    if response.status() == reqwest::StatusCode::NOT_FOUND {
        return Ok(None);
    }
    Ok(Some(response.error_for_status()?.json().await?))
}

/// Copy orrery's suggestions, until hydra keeps its own.
pub async fn synchronize() {
    if !CopyKeeper::now().orrery_keeps_copies() {
        return;
    }

    let orrery = Orrery {
        client: reqwest::Client::new(),
    };

    loop {
        let pause = match round(db(), &orrery).await {
            Ok(()) => BETWEEN_ROUNDS,
            Err(e) => {
                eprintln!("Suggestion sync error: {e:#}");
                AFTER_FAILURE
            }
        };

        sleep(pause).await;
    }
}

/// Copy every suggestion changed since the cursor, then delete the copies
/// of those orrery no longer has.
///
/// A suggestion that can't be copied ends the round there, with the cursor
/// left before its page, so that it's tried again rather than passed over.
pub(crate) async fn round(pool: &SqlitePool, feed: &impl Feed) -> Result<(), Error> {
    let (mut since, mut last_id) = cursor(pool).await?;

    loop {
        let Some(page) = feed.page(since, last_id).await? else {
            return Ok(());
        };

        for suggestion in &page {
            copy(pool, suggestion)
                .await
                .map_err(|e| anyhow!("suggestion {}: {e:#}", suggestion.id))?;
            since = suggestion.changed.parse()?;
            last_id = suggestion.id;
        }

        if !page.is_empty() {
            misc::set_in(pool, CURSOR_CHANGED, since.to_string()).await?;
            misc::set_in(pool, CURSOR_ID, last_id).await?;
        }

        if page.len() < PAGE {
            break;
        }
    }

    sweep(pool, feed).await
}

/// Where the last round stopped: when orrery last changed the last
/// suggestion copied, and its id; the beginning, before any.
async fn cursor(pool: &SqlitePool) -> Result<(jiff::Timestamp, i32), Error> {
    let changed: Option<String> = misc::get_in(pool, CURSOR_CHANGED).await?;
    let id: Option<i32> = misc::get_in(pool, CURSOR_ID).await?;

    Ok((
        changed
            .map(|changed| changed.parse())
            .transpose()?
            .unwrap_or(jiff::Timestamp::UNIX_EPOCH),
        id.unwrap_or(0),
    ))
}

/// Make the copy of `suggestion` as orrery has it now, keeping the id it
/// has here.
async fn copy(pool: &SqlitePool, suggestion: &OrrerySuggestion) -> Result<(), Error> {
    let suggestion_id = Ulid::new().to_string();
    let when = TimeString::try_from(suggestion.created.clone())?;
    sqlx::query!(
        r#"INSERT INTO "suggestions"
             ("suggestion_id", "user_id", "orrery_id", "when", "kind", "about", "name",
              "email", "title", "text", "handled", "staff_notes")
           VALUES (?, NULL, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
           ON CONFLICT ("orrery_id") DO UPDATE SET
             "when" = excluded."when",
             "kind" = excluded."kind",
             "about" = excluded."about",
             "name" = excluded."name",
             "email" = excluded."email",
             "title" = excluded."title",
             "text" = excluded."text",
             "handled" = excluded."handled",
             "staff_notes" = excluded."staff_notes""#,
        suggestion_id,
        suggestion.id,
        when,
        suggestion.kind,
        suggestion.about,
        suggestion.name,
        suggestion.email,
        suggestion.title,
        suggestion.text,
        suggestion.handled,
        suggestion.staff_notes,
    )
    .execute(pool)
    .await?;
    Ok(())
}

/// Delete the copies of the suggestions orrery no longer has.
async fn sweep(pool: &SqlitePool, feed: &impl Feed) -> Result<(), Error> {
    // The copies are listed before orrery's ids are read, so that one
    // copied meanwhile isn't taken for one orrery lacks.
    let copied: Vec<i32> = sqlx::query_scalar!(
        r#"SELECT "orrery_id" AS "orrery_id!: i32" FROM "suggestions"
           WHERE "orrery_id" IS NOT NULL"#
    )
    .fetch_all(pool)
    .await?;

    let Some(ids) = feed.ids().await? else {
        return Ok(());
    };
    let present: HashSet<i32> = ids.into_iter().collect();
    let absent: Vec<i32> = copied
        .iter()
        .copied()
        .filter(|id| !present.contains(id))
        .collect();

    if absent.len() > SWEEP_FLOOR.max(copied.len() / SWEEP_FRACTION) {
        return Err(anyhow!(
            "orrery's suggestion ids would delete {} of {} copies",
            absent.len(),
            copied.len()
        ));
    }

    for id in absent {
        sqlx::query!(r#"DELETE FROM "suggestions" WHERE "orrery_id" = ?"#, id)
            .execute(pool)
            .await?;
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use assert2::check;
    use common::message::suggestion::{
        Suggestion, SuggestionList, SuggestionOrigin, SuggestionUpdate, SuggestionUpdated,
    };

    use super::*;
    use crate::suggestions::{listed, tests::pool, updated};

    /// Orrery as the feed's contract has it: its suggestions, paged by
    /// when each last changed, then by id. `None` stands for a feed not
    /// served yet.
    struct Fake {
        suggestions: Mutex<Option<Vec<OrrerySuggestion>>>,
        pages_read: Mutex<usize>,
    }

    impl Fake {
        fn serving(suggestions: Vec<OrrerySuggestion>) -> Fake {
            Fake {
                suggestions: Mutex::new(Some(suggestions)),
                pages_read: Mutex::new(0),
            }
        }

        fn not_serving() -> Fake {
            Fake {
                suggestions: Mutex::new(None),
                pages_read: Mutex::new(0),
            }
        }

        fn change(&self, change: impl FnOnce(&mut Vec<OrrerySuggestion>)) {
            change(self.suggestions.lock().unwrap().as_mut().unwrap());
        }

        fn pages_read(&self) -> usize {
            *self.pages_read.lock().unwrap()
        }
    }

    impl Feed for Fake {
        async fn page(
            &self,
            since: jiff::Timestamp,
            last_id: i32,
        ) -> Result<Option<Vec<OrrerySuggestion>>, Error> {
            *self.pages_read.lock().unwrap() += 1;
            let suggestions = self.suggestions.lock().unwrap().clone();
            Ok(suggestions.map(|suggestions| {
                let mut after: Vec<OrrerySuggestion> = suggestions
                    .into_iter()
                    .filter(|s| {
                        let changed: jiff::Timestamp = s.changed.parse().unwrap();
                        (changed, s.id) > (since, last_id)
                    })
                    .collect();
                after.sort_by_key(|s| (s.changed.parse::<jiff::Timestamp>().unwrap(), s.id));
                after.truncate(PAGE);
                after
            }))
        }

        async fn ids(&self) -> Result<Option<Vec<i32>>, Error> {
            let suggestions = self.suggestions.lock().unwrap().clone();
            Ok(suggestions.map(|suggestions| {
                let mut ids: Vec<i32> = suggestions.iter().map(|s| s.id).collect();
                ids.sort();
                ids
            }))
        }
    }

    /// Orrery's suggestion `id`, made and last changed `minute` minutes
    /// into the day.
    fn orrery(id: i32, minute: u32) -> OrrerySuggestion {
        OrrerySuggestion {
            id,
            kind: "project".into(),
            about: "artifact-inspector".into(),
            name: "Ada Lovelace".into(),
            email: "ada@example.org".into(),
            title: "Suggest an Edit".into(),
            text: format!("Suggestion {id}"),
            handled: false,
            staff_notes: String::new(),
            created: at(minute),
            changed: at(minute),
        }
    }

    fn at(minute: u32) -> String {
        format!("2026-12-10T{:02}:{:02}:00.5Z", minute / 60, minute % 60)
    }

    async fn all(pool: &SqlitePool) -> Vec<Suggestion> {
        listed(
            pool,
            &SuggestionList {
                include_handled: true,
                limit: 1000,
            },
        )
        .await
        .unwrap()
    }

    async fn copy_of(pool: &SqlitePool, orrery_id: i32) -> Option<Suggestion> {
        all(pool)
            .await
            .into_iter()
            .find(|s| s.origin.orrery_id() == Some(orrery_id))
    }

    #[tokio::test]
    async fn a_feed_not_served_yet_is_nothing_yet() {
        let pool = pool().await;
        let feed = Fake::not_serving();

        check!(round(&pool, &feed).await.is_ok());
        check!(all(&pool).await.is_empty());
        check!(cursor(&pool).await.unwrap() == (jiff::Timestamp::UNIX_EPOCH, 0));
    }

    #[tokio::test]
    async fn a_404_is_not_served_yet_and_other_failures_are_faults() {
        let answer = |status: u16, body: &'static str| {
            reqwest::Response::from(http::Response::builder().status(status).body(body).unwrap())
        };

        let missing = served::<Vec<i32>>(answer(404, "Not Found")).await;
        check!(missing.unwrap() == None);

        let ids = served::<Vec<i32>>(answer(200, "[1, 2, 3]")).await;
        check!(ids.unwrap() == Some(vec![1, 2, 3]));

        check!(served::<Vec<i32>>(answer(500, "")).await.is_err());
        check!(served::<Vec<i32>>(answer(401, "")).await.is_err());
    }

    #[tokio::test]
    async fn every_page_is_copied_and_the_cursor_kept_after_the_last() {
        let pool = pool().await;
        // More than two pages, three of them changed at one moment.
        let mut suggestions: Vec<OrrerySuggestion> =
            (1..=120).map(|id| orrery(id, 600 + id as u32)).collect();
        for id in [118, 119, 120] {
            suggestions[id - 1].changed = at(900);
        }
        let feed = Fake::serving(suggestions);

        round(&pool, &feed).await.unwrap();
        check!(all(&pool).await.len() == 120);
        check!(feed.pages_read() == 3);
        check!(cursor(&pool).await.unwrap() == (at(900).parse().unwrap(), 120));

        // The next round starts after the cursor, and finds nothing new.
        round(&pool, &feed).await.unwrap();
        check!(feed.pages_read() == 4);
        check!(all(&pool).await.len() == 120);
    }

    #[tokio::test]
    async fn a_change_in_orrery_overwrites_the_copy() {
        let pool = pool().await;
        let feed = Fake::serving(vec![orrery(7, 600), orrery(8, 601)]);
        round(&pool, &feed).await.unwrap();
        let first = copy_of(&pool, 7).await.unwrap();

        check!(
            first.origin
                == SuggestionOrigin::Orrery {
                    orrery_id: 7,
                    kind: "project".into(),
                    about: "artifact-inspector".into(),
                }
        );
        check!(first.when.to_string() == "2026-12-10T10:00:00.5Z");
        check!(!first.handled);

        feed.change(|suggestions| {
            suggestions[0].handled = true;
            suggestions[0].staff_notes = "Fixed the URL.".into();
            suggestions[0].changed = at(700);
        });
        round(&pool, &feed).await.unwrap();

        let second = copy_of(&pool, 7).await.unwrap();
        check!(second.suggestion_id == first.suggestion_id);
        check!(second.handled);
        check!(second.staff_notes == "Fixed the URL.");
        check!(second.when == first.when, "still when it was made");
        check!(all(&pool).await.len() == 2);
    }

    #[tokio::test]
    async fn the_copies_orrery_no_longer_has_are_deleted() {
        let pool = pool().await;
        let feed = Fake::serving((1..=5).map(|id| orrery(id, 600 + id as u32)).collect());
        round(&pool, &feed).await.unwrap();

        feed.change(|suggestions| suggestions.retain(|s| s.id != 3));
        round(&pool, &feed).await.unwrap();

        check!(copy_of(&pool, 3).await.is_none());
        check!(all(&pool).await.len() == 4);
    }

    #[tokio::test]
    async fn a_sweep_that_would_take_too_many_is_refused() {
        let pool = pool().await;
        let feed = Fake::serving((1..=20).map(|id| orrery(id, 600 + id as u32)).collect());
        round(&pool, &feed).await.unwrap();

        feed.change(|suggestions| suggestions.clear());
        check!(round(&pool, &feed).await.is_err());
        check!(all(&pool).await.len() == 20);
    }

    #[tokio::test]
    async fn the_sweep_leaves_suggestions_made_here() {
        let pool = pool().await;
        sqlx::raw_sql(
            r#"INSERT INTO "suggestions" ("suggestion_id", "user_id", "when", "kind", "about", "text")
               VALUES ('01JN83CEPG945JDYRZAJT1BQRS', '01JN83CEPG945JDYRZAJT1BQRA',
                       '2026-12-10T09:00:00Z', 'project', '01JN83CEPG945JDYRZAJT1BQRW', 'Mine')"#,
        )
        .execute(&pool)
        .await
        .unwrap();
        let feed = Fake::serving(vec![orrery(1, 600)]);

        round(&pool, &feed).await.unwrap();

        check!(all(&pool).await.len() == 2);
    }

    #[tokio::test]
    async fn a_copy_is_orrerys_to_mark_until_cutover() {
        let pool = pool().await;
        round(&pool, &Fake::serving(vec![orrery(7, 600)]))
            .await
            .unwrap();
        let copy = copy_of(&pool, 7).await.unwrap();
        let update = SuggestionUpdate {
            suggestion_id: copy.suggestion_id,
            handled: true,
            staff_notes: "Done here.".into(),
        };

        let refused = updated(&pool, &update, CopyKeeper::Orrery).await.unwrap();
        check!(let SuggestionUpdated::KeptByOrrery(_) = refused);
        check!(!copy_of(&pool, 7).await.unwrap().handled);

        let taken = updated(&pool, &update, CopyKeeper::Hydra).await.unwrap();
        check!(let SuggestionUpdated::Updated(_) = taken);
        check!(copy_of(&pool, 7).await.unwrap().handled);
    }
}
