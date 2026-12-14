//! The copy of orrery's possible duplicates kept until cutover.
//!
//! Pairs come a page at a time, in the order orrery last changed them
//! (`/staff/sync/possible_duplicates`): one just found, and one staff have
//! since decided on, which overwrites the copy. Orrery holds back the rows
//! changed in the last half minute, which may not have committed yet, so the
//! cursor never passes a row it hasn't sent; copying a row again changes
//! nothing. A pair goes from orrery only with one of its projects; those are
//! found by comparing every id orrery still has
//! (`/staff/sync/possible_duplicate_ids`).
//!
//! Every instance copies for itself, as the project sync does, keeping its
//! own cursor, and peers each copy as well.
//!
//! Until orrery serves these it answers 404, which is taken for "nothing
//! yet", not a fault.
//!
//! A copy tells no one of itself, and holds back what orrery holds back.

use std::collections::HashSet;
use std::future::Future;
use std::time::Duration;

use anyhow::{Error, anyhow};
use common::{misc, primary::CopyKeeper, timestring::TimeString};
use serde::de::DeserializeOwned;
use sqlx::SqlitePool;
use tokio::time::sleep;
use ulid::Ulid;

use super::{Pairs, Peered, PossibleDuplicate};

/// Orrery's page of pairs holds at most this many.
const PAGE: usize = 50;

/// The pause between rounds, each of which reads to the end of the feed.
const BETWEEN_ROUNDS: Duration = Duration::from_secs(15 * 60);

/// The pause after a round that failed.
const AFTER_FAILURE: Duration = Duration::from_secs(60);

/// The most copies one sweep may delete: this many, or one in
/// [`SWEEP_FRACTION`] of them, whichever is more. A pair goes from orrery
/// with a deleted project, now and then; a list of ids that would take more
/// is a fault on its side, and is refused, since the copies it took would
/// never be sent again.
const SWEEP_FLOOR: usize = 10;
const SWEEP_FRACTION: usize = 100;

const CURSOR_CHANGED: &str = "possible-duplicate-sync-changed";
const CURSOR_ID: &str = "possible-duplicate-sync-id";

/// One of orrery's possible duplicates, as `/staff/sync/possible_duplicates`
/// sends it.
#[derive(Debug, Clone, serde::Deserialize)]
pub struct OrreryPair {
    pub id: i32,

    /// The later project, by ULID.
    pub project: String,

    /// The earlier project it matches, by ULID.
    pub matches: String,
    pub same_name: bool,
    pub same_website: bool,
    pub found: String,

    /// "" while undecided; "distinct", "project" or "matches".
    pub resolution: String,
    pub resolved_at: Option<String>,

    /// Who decided, by ULID; blank if nobody has, or their account is gone.
    pub resolved_by: String,

    /// When it last changed in any way, which the feed pages by.
    pub changed: String,
}

impl OrreryPair {
    /// The pair as it's kept here.
    fn copy(&self) -> Result<PossibleDuplicate, Error> {
        let time = |text: &str| -> Result<TimeString, Error> {
            Ok(TimeString::from(text.parse::<jiff::Timestamp>()?))
        };

        Ok(PossibleDuplicate {
            project_id: self.project.parse()?,
            matches_id: self.matches.parse()?,
            orrery_id: Some(self.id),
            same_name: self.same_name,
            same_website: self.same_website,
            found: time(&self.found)?,
            resolution: self.resolution.parse()?,
            resolved_at: self.resolved_at.as_deref().map(time).transpose()?,
            resolved_by: Some(self.resolved_by.as_str())
                .filter(|user_id| !user_id.is_empty())
                .map(Ulid::from_string)
                .transpose()?,
        })
    }
}

/// Where pairs are copied from. Each answer is `None` while orrery doesn't
/// serve it yet.
pub(crate) trait Feed: Sync {
    /// The pairs changed after `since`, then after `last_id` among those
    /// changed at that moment, oldest first, at most [`PAGE`].
    fn page(
        &self,
        since: jiff::Timestamp,
        last_id: i32,
    ) -> impl Future<Output = Result<Option<Vec<OrreryPair>>, Error>> + Send;

    /// Every pair's id.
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
    ) -> Result<Option<Vec<OrreryPair>>, Error> {
        let response = self
            .client
            .get("https://scistarter.org/staff/sync/possible_duplicates")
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
            .get("https://scistarter.org/staff/sync/possible_duplicate_ids")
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

/// Copy orrery's possible duplicates, until hydra keeps its own.
pub async fn synchronize() {
    if !CopyKeeper::now().orrery_keeps_copies() {
        return;
    }

    let orrery = Orrery {
        client: reqwest::Client::new(),
    };

    loop {
        let pause = match round(&Peered, &orrery).await {
            Ok(()) => BETWEEN_ROUNDS,
            Err(e) => {
                tracing::error!("Possible-duplicate sync error: {e:#}");
                AFTER_FAILURE
            }
        };

        sleep(pause).await;
    }
}

/// Copy every pair changed since the cursor, then delete the copies of
/// those orrery no longer has.
///
/// A pair that can't be copied ends the round there, with the cursor left
/// before its page, so that it's tried again rather than passed over.
pub(crate) async fn round(pairs: &impl Pairs, feed: &impl Feed) -> Result<(), Error> {
    let pool = pairs.pool();
    let (mut since, mut last_id) = cursor(pool).await?;

    loop {
        let Some(page) = feed.page(since, last_id).await? else {
            return Ok(());
        };

        for pair in &page {
            let copy = pair
                .copy()
                .map_err(|e| anyhow!("possible duplicate {}: {e:#}", pair.id))?;
            pairs
                .put(&copy)
                .await
                .map_err(|e| anyhow!("possible duplicate {}: {e:#}", pair.id))?;
            since = pair.changed.parse()?;
            last_id = pair.id;
        }

        if !page.is_empty() {
            misc::set_in(pool, CURSOR_CHANGED, since.to_string()).await?;
            misc::set_in(pool, CURSOR_ID, last_id).await?;
        }

        if page.len() < PAGE {
            break;
        }
    }

    sweep(pairs, feed).await
}

/// Where the last round stopped: when orrery last changed the last pair
/// copied, and its id; the beginning, before any.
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

/// Delete the copies of the pairs orrery no longer has.
async fn sweep(pairs: &impl Pairs, feed: &impl Feed) -> Result<(), Error> {
    // The copies are listed before orrery's ids are read, so that one
    // copied meanwhile isn't taken for one orrery lacks.
    let copied = sqlx::query!(
        r#"SELECT "orrery_id" AS "orrery_id!: i32", "project_id", "matches_id"
           FROM "possible_duplicates" WHERE "orrery_id" IS NOT NULL"#
    )
    .fetch_all(pairs.pool())
    .await?;

    let Some(ids) = feed.ids().await? else {
        return Ok(());
    };
    let present: HashSet<i32> = ids.into_iter().collect();
    let absent: Vec<_> = copied
        .iter()
        .filter(|copy| !present.contains(&copy.orrery_id))
        .collect();

    if absent.len() > SWEEP_FLOOR.max(copied.len() / SWEEP_FRACTION) {
        return Err(anyhow!(
            "orrery's possible-duplicate ids would delete {} of {} copies",
            absent.len(),
            copied.len()
        ));
    }

    for copy in absent {
        pairs
            .remove((copy.project_id.parse()?, copy.matches_id.parse()?))
            .await?;
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use assert2::check;

    use super::*;
    use crate::project::possible_duplicate::{
        Resolution,
        tests::{Local, all},
    };
    use crate::test_db::database;

    /// Orrery as the feed's contract has it: its pairs, paged by when each
    /// last changed, then by id. `None` stands for a feed not served yet.
    struct Fake {
        pairs: Mutex<Option<Vec<OrreryPair>>>,
        pages_read: Mutex<usize>,
    }

    impl Fake {
        fn serving(pairs: Vec<OrreryPair>) -> Fake {
            Fake {
                pairs: Mutex::new(Some(pairs)),
                pages_read: Mutex::new(0),
            }
        }

        fn not_serving() -> Fake {
            Fake {
                pairs: Mutex::new(None),
                pages_read: Mutex::new(0),
            }
        }

        fn change(&self, change: impl FnOnce(&mut Vec<OrreryPair>)) {
            change(self.pairs.lock().unwrap().as_mut().unwrap());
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
        ) -> Result<Option<Vec<OrreryPair>>, Error> {
            *self.pages_read.lock().unwrap() += 1;
            let pairs = self.pairs.lock().unwrap().clone();
            Ok(pairs.map(|pairs| {
                let mut after: Vec<OrreryPair> = pairs
                    .into_iter()
                    .filter(|p| {
                        let changed: jiff::Timestamp = p.changed.parse().unwrap();
                        (changed, p.id) > (since, last_id)
                    })
                    .collect();
                after.sort_by_key(|p| (p.changed.parse::<jiff::Timestamp>().unwrap(), p.id));
                after.truncate(PAGE);
                after
            }))
        }

        async fn ids(&self) -> Result<Option<Vec<i32>>, Error> {
            let pairs = self.pairs.lock().unwrap().clone();
            Ok(pairs.map(|pairs| {
                let mut ids: Vec<i32> = pairs.iter().map(|p| p.id).collect();
                ids.sort();
                ids
            }))
        }
    }

    /// Orrery's undecided pair `id`, of two projects of its own, found and
    /// last changed `minute` minutes into the day.
    fn orrery(id: i32, minute: u32) -> OrreryPair {
        OrreryPair {
            id,
            project: Ulid::new().to_string(),
            matches: Ulid::new().to_string(),
            same_name: true,
            same_website: false,
            found: at(minute),
            resolution: String::new(),
            resolved_at: None,
            resolved_by: String::new(),
            changed: at(minute),
        }
    }

    fn at(minute: u32) -> String {
        format!("2026-12-10T{:02}:{:02}:00.5Z", minute / 60, minute % 60)
    }

    async fn copy_of(pool: &SqlitePool, orrery_id: i32) -> Option<PossibleDuplicate> {
        all(pool)
            .await
            .into_iter()
            .find(|pair| pair.orrery_id == Some(orrery_id))
    }

    #[tokio::test]
    async fn a_feed_not_served_yet_is_nothing_yet() {
        let pool = database(None).await;

        check!(
            round(&Local(pool.clone()), &Fake::not_serving())
                .await
                .is_ok()
        );
        check!(all(&pool).await.is_empty());
        check!(cursor(&pool).await.unwrap() == (jiff::Timestamp::UNIX_EPOCH, 0));
    }

    #[tokio::test]
    async fn a_404_is_not_served_yet_and_other_failures_are_faults() {
        let answer = |status: u16, body: &'static str| {
            reqwest::Response::from(
                poem::http::Response::builder()
                    .status(status)
                    .body(body)
                    .unwrap(),
            )
        };

        let missing = served::<Vec<i32>>(answer(404, "Not Found")).await;
        check!(missing.unwrap() == None);

        let ids = served::<Vec<i32>>(answer(200, "[1, 2, 3]")).await;
        check!(ids.unwrap() == Some(vec![1, 2, 3]));

        check!(served::<Vec<i32>>(answer(500, "")).await.is_err());
        check!(served::<Vec<i32>>(answer(401, "")).await.is_err());
    }

    #[test]
    fn a_pair_reads_as_orrery_sends_it() {
        let sent: Vec<OrreryPair> = serde_json::from_str(
            r#"[{"id": 7, "project": "01JKXMG6RD1WASJ3YTYE7QM9KM",
                 "matches": "01JKXMG6T0JYGZQGF729A8MHCE", "same_name": true,
                 "same_website": true, "found": "2026-12-10T20:11:00.123456Z",
                 "resolution": "matches", "resolved_at": "2026-12-11T09:00:00Z",
                 "resolved_by": "01JKXMG6SWC35V24XHKNK9NGC7",
                 "changed": "2026-12-11T09:00:00.000001Z"}]"#,
        )
        .unwrap();
        let copy = sent[0].copy().unwrap();

        check!(copy.project_id.to_string() == "01JKXMG6RD1WASJ3YTYE7QM9KM");
        check!(copy.matches_id.to_string() == "01JKXMG6T0JYGZQGF729A8MHCE");
        check!(copy.orrery_id == Some(7));
        check!(copy.same_name && copy.same_website);
        check!(copy.found.to_string() == "2026-12-10T20:11:00.123456Z");
        check!(copy.resolution == Resolution::Matches);
        check!(copy.resolved_at.unwrap().to_string() == "2026-12-11T09:00:00Z");
        check!(copy.resolved_by.unwrap().to_string() == "01JKXMG6SWC35V24XHKNK9NGC7");

        let undecided = orrery(8, 600).copy().unwrap();
        check!(undecided.resolution == Resolution::Undecided);
        check!(undecided.resolved_at == None);
        check!(undecided.resolved_by == None);

        let unknown = OrreryPair {
            resolution: "maybe".into(),
            ..orrery(9, 600)
        };
        check!(unknown.copy().is_err());
    }

    #[tokio::test]
    async fn every_page_is_copied_and_the_cursor_kept_after_the_last() {
        let pool = database(None).await;
        let pairs = Local(pool.clone());
        // More than two pages, three of them changed at one moment.
        let mut sent: Vec<OrreryPair> = (1..=120).map(|id| orrery(id, 600 + id as u32)).collect();
        for id in [118, 119, 120] {
            sent[id - 1].changed = at(900);
        }
        let feed = Fake::serving(sent);

        round(&pairs, &feed).await.unwrap();
        check!(all(&pool).await.len() == 120);
        check!(feed.pages_read() == 3);
        check!(cursor(&pool).await.unwrap() == (at(900).parse().unwrap(), 120));

        // The next round starts after the cursor, and finds nothing new.
        round(&pairs, &feed).await.unwrap();
        check!(feed.pages_read() == 4);
        check!(all(&pool).await.len() == 120);
    }

    #[tokio::test]
    async fn a_decision_in_orrery_overwrites_the_copy() {
        let pool = database(None).await;
        let pairs = Local(pool.clone());
        let feed = Fake::serving(vec![orrery(7, 600), orrery(8, 601)]);
        round(&pairs, &feed).await.unwrap();
        let first = copy_of(&pool, 7).await.unwrap();
        check!(first.resolution == Resolution::Undecided);

        let staff = Ulid::new();
        feed.change(|sent| {
            sent[0].resolution = "distinct".into();
            sent[0].resolved_at = Some(at(700));
            sent[0].resolved_by = staff.to_string();
            sent[0].changed = at(700);
        });
        round(&pairs, &feed).await.unwrap();

        let second = copy_of(&pool, 7).await.unwrap();
        check!(second.key() == first.key());
        check!(second.resolution == Resolution::Distinct);
        check!(second.resolved_by == Some(staff));
        check!(second.found == first.found, "still when it was found");
        check!(all(&pool).await.len() == 2);
    }

    #[tokio::test]
    async fn the_copies_orrery_no_longer_has_are_deleted() {
        let pool = database(None).await;
        let pairs = Local(pool.clone());
        let feed = Fake::serving((1..=5).map(|id| orrery(id, 600 + id as u32)).collect());
        round(&pairs, &feed).await.unwrap();

        feed.change(|sent| sent.retain(|p| p.id != 3));
        round(&pairs, &feed).await.unwrap();

        check!(copy_of(&pool, 3).await.is_none());
        check!(all(&pool).await.len() == 4);
    }

    #[tokio::test]
    async fn a_sweep_that_would_take_too_many_is_refused() {
        let pool = database(None).await;
        let pairs = Local(pool.clone());
        let feed = Fake::serving((1..=20).map(|id| orrery(id, 600 + id as u32)).collect());
        round(&pairs, &feed).await.unwrap();

        feed.change(|sent| sent.clear());
        check!(round(&pairs, &feed).await.is_err());
        check!(all(&pool).await.len() == 20);
    }

    #[tokio::test]
    async fn the_sweep_leaves_pairs_found_here() {
        let pool = database(None).await;
        let pairs = Local(pool.clone());
        let mine = PossibleDuplicate {
            orrery_id: None,
            ..orrery(1, 600).copy().unwrap()
        };
        pairs.put(&mine).await.unwrap();

        round(&pairs, &Fake::serving(vec![orrery(1, 600)]))
            .await
            .unwrap();

        check!(all(&pool).await.len() == 2);
        check!(all(&pool).await.contains(&mine));
    }

    #[test]
    fn a_copy_is_orrerys_to_decide_until_cutover() {
        let copy = orrery(7, 600).copy().unwrap();
        check!(copy.kept_by_orrery() == CopyKeeper::now().orrery_keeps_copies());
    }
}
