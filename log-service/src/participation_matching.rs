//! orrery's events matched against a bridge's own rows, where neither copy of
//! a contribution can be taken as whole.
//!
//! Where a bridge here credits what orrery's copy of the same platform does,
//! the bridge is the importer of record and orrery's copy is not imported
//! (see `BridgeCoverage`). That takes the bridge to have credited everything
//! it covers. For a while it did not: until it matched classifiers by the id
//! on each account, it matched through a mapping orrery sent whole now and
//! then, and a classification read before its classifier reached the mapping
//! was logged with nobody to credit, for good. Nor is orrery's copy whole
//! for that time: its folds were unserialized until September 2026, so
//! concurrent workers overwrote each other's repetitions.
//!
//! Neither copy credits anything that was not done -- the bridge logs one
//! row per contribution, and orrery's lost updates only lose -- so where the
//! two disagree, the larger is the nearer, and what both hold is counted
//! once. Each of orrery's events is matched with the bridge's rows it could
//! have folded in, and only its repetitions no row accounts for are logged:
//! [`allocate`].
//!
//! orrery folds a contribution into an event of the same account and
//! project less than [`FOLD`] either side of it, so an event can account for
//! a bridge row that near it and no other. Where events overlap -- a fold
//! that raced made two where there should have been one -- a row is matched
//! with one of them only, so the overlap is not counted twice.

use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap, HashSet};
use std::str::FromStr;

use anyhow::Result;
use jiff::{SignedDuration, Timestamp};

use crate::database::Database;

/// How far from an event orrery folds a contribution into it: its
/// `THRESHOLD`, either side of the event's time and short of it.
pub const FOLD: SignedDuration = SignedDuration::from_hours(8);

/// One of orrery's events, as matching sees it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Claim {
    /// The event's id in orrery.
    pub source_id: i32,
    pub when: Timestamp,
    pub repetitions: u32,
}

/// How many of each event's repetitions the bridge's `rows` account for, by
/// event; an event no row accounts for has none.
///
/// As many repetitions as possible are matched, which is what counts the
/// most the two copies can share once. The rows are taken in time order,
/// and each goes to the event, among those still short and near enough to
/// have folded it in, whose reach ends soonest -- every event reaches the
/// same distance, so the earliest. An event that ends later can still be
/// matched with a later row; one that ends sooner cannot, which is why
/// giving the row to it never costs a match.
pub fn allocate(claims: &[Claim], rows: &[Timestamp]) -> HashMap<i32, u32> {
    let mut claims: Vec<Claim> = claims.to_vec();
    claims.sort_by_key(|claim| (claim.when, claim.source_id));

    let mut rows = rows.to_vec();
    rows.sort();

    let mut matched: HashMap<i32, u32> = HashMap::new();
    let mut remaining: Vec<u32> = claims.iter().map(|claim| claim.repetitions).collect();
    // The events near enough to a row not yet passed, soonest first, by
    // their place in `claims`.
    let mut open: BinaryHeap<Reverse<usize>> = BinaryHeap::new();
    let mut next = 0;

    for row in rows {
        while next < claims.len() && claims[next].when < row + FOLD {
            open.push(Reverse(next));
            next += 1;
        }

        while let Some(&Reverse(index)) = open.peek() {
            if claims[index].when <= row - FOLD || remaining[index] == 0 {
                open.pop();
            } else {
                break;
            }
        }

        if let Some(&Reverse(index)) = open.peek() {
            remaining[index] -= 1;
            *matched.entry(claims[index].source_id).or_default() += 1;
        }
    }

    matched
}

/// The bridge rows an event is matched with: those of an account and a
/// project, logged under the bridge's own origin.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Group {
    pub user_id: String,
    pub entity_id: String,
    pub origin: i16,
}

/// The events being matched, by id.
pub async fn matched_ids() -> Result<HashSet<i32>> {
    Ok(
        sqlx::query_scalar!(r#"SELECT source_id AS "source_id!: i32" FROM participation_matched"#)
            .fetch_all(common::shared::db())
            .await?
            .into_iter()
            .collect(),
    )
}

/// The group event `source_id` is matched in, if it is.
pub async fn group_of(source_id: i32) -> Result<Option<Group>> {
    Ok(sqlx::query!(
        r#"SELECT user_id, entity_id, origin AS "origin: i16"
           FROM participation_matched WHERE source_id = ?"#,
        source_id
    )
    .fetch_optional(common::shared::db())
    .await?
    .map(|row| Group {
        user_id: row.user_id,
        entity_id: row.entity_id,
        origin: row.origin,
    }))
}

/// Match event `source_id` in `group` as `claim` has it, in place of
/// wherever it was matched before.
pub async fn place(group: &Group, claim: Claim) -> Result<()> {
    let when = claim.when.to_string();
    let repetitions = i64::from(claim.repetitions);

    sqlx::query!(
        r#"INSERT INTO participation_matched
               (source_id, user_id, entity_id, origin, "when", repetitions)
           VALUES (?, ?, ?, ?, ?, ?)
           ON CONFLICT (source_id) DO UPDATE SET
               user_id = excluded.user_id,
               entity_id = excluded.entity_id,
               origin = excluded.origin,
               "when" = excluded."when",
               repetitions = excluded.repetitions"#,
        claim.source_id,
        group.user_id,
        group.entity_id,
        group.origin,
        when,
        repetitions,
    )
    .execute(common::shared::db())
    .await?;

    Ok(())
}

/// Stop matching event `source_id`.
pub async fn remove(source_id: i32) -> Result<()> {
    sqlx::query!(
        "DELETE FROM participation_matched WHERE source_id = ?",
        source_id
    )
    .execute(common::shared::db())
    .await?;

    Ok(())
}

/// The events matched in `group`.
pub async fn claims(group: &Group) -> Result<Vec<Claim>> {
    sqlx::query!(
        r#"SELECT source_id AS "source_id!: i32", "when", repetitions
           FROM participation_matched
           WHERE user_id = ? AND entity_id = ? AND origin = ?"#,
        group.user_id,
        group.entity_id,
        group.origin,
    )
    .fetch_all(common::shared::db())
    .await?
    .into_iter()
    .map(|row| {
        Ok(Claim {
            source_id: row.source_id,
            when: Timestamp::from_str(&row.when)?,
            repetitions: u32::try_from(row.repetitions)?,
        })
    })
    .collect()
}

/// The times of `group`'s bridge rows: those the bridge logged, which name
/// no task, unlike everything orrery files.
pub async fn bridge_rows(database: &Database, group: &Group) -> Result<Vec<Timestamp>> {
    use datafusion::arrow::array::{Array, StringArray, StringViewArray};

    // Both are ULIDs, so interpolating them is safe once they are seen to be.
    let ulid = |id: &str| !id.is_empty() && id.chars().all(|c| c.is_ascii_alphanumeric());
    anyhow::ensure!(
        ulid(&group.user_id) && ulid(&group.entity_id),
        "not a ULID among {group:?}"
    );

    let sql = format!(
        "SELECT `when` FROM participation_realtime \
         WHERE user_id = '{user}' AND entity_id = '{entity}' \
           AND origin = {origin} AND task_name IS NULL",
        user = group.user_id,
        entity = group.entity_id,
        origin = group.origin,
    );

    let batches = database.context().sql(&sql).await?.collect().await?;
    let mut times = Vec::new();

    for batch in batches {
        let column = batch.column(0);
        for i in 0..batch.num_rows() {
            if column.is_null(i) {
                continue;
            }

            let when = if let Some(a) = column.as_any().downcast_ref::<StringArray>() {
                a.value(i)
            } else if let Some(a) = column.as_any().downcast_ref::<StringViewArray>() {
                a.value(i)
            } else {
                anyhow::bail!("participation `when` is not a string column");
            };

            // The bridges write RFC 3339 and nothing else; a time that does
            // not read could have been folded in nowhere.
            match Timestamp::from_str(when) {
                Ok(when) => times.push(when),
                Err(e) => eprintln!("Unreadable bridge row time {when:?} in {group:?}: {e}"),
            }
        }
    }

    Ok(times)
}

#[cfg(test)]
mod tests {
    use assert2::check;

    use super::*;

    fn at(when: &str) -> Timestamp {
        when.parse().unwrap()
    }

    fn claim(source_id: i32, when: &str, repetitions: u32) -> Claim {
        Claim {
            source_id,
            when: at(when),
            repetitions,
        }
    }

    /// One row a minute from `from`, `count` of them.
    fn rows(from: &str, count: i64) -> Vec<Timestamp> {
        (0..count)
            .map(|minute| at(from) + SignedDuration::from_mins(minute))
            .collect()
    }

    #[test]
    fn where_the_bridge_holds_more_orrerys_event_is_accounted_for_whole() {
        let matched = allocate(
            &[claim(1, "2026-03-21T20:06:12Z", 24)],
            &rows("2026-03-21T20:06:12Z", 73),
        );
        check!(matched == HashMap::from([(1, 24)]));
    }

    #[test]
    fn where_the_bridge_holds_nothing_nothing_is_accounted_for() {
        let matched = allocate(&[claim(1, "2026-04-02T18:23:51Z", 471)], &[]);
        check!(matched.is_empty());
    }

    #[test]
    fn where_the_bridge_holds_fewer_only_what_it_holds_is_accounted_for() {
        let matched = allocate(
            &[claim(1, "2026-04-02T18:23:51Z", 471)],
            &rows("2026-04-02T18:30:00Z", 9),
        );
        check!(matched == HashMap::from([(1, 9)]));
    }

    /// A raced fold left three events where one should be: a row is
    /// matched with one of them, never two.
    #[test]
    fn events_that_overlap_share_no_row() {
        let claims = [
            claim(1, "2026-03-21T20:06:12Z", 10),
            claim(2, "2026-03-21T20:06:21Z", 8),
            claim(3, "2026-03-21T20:07:00Z", 6),
        ];

        let matched = allocate(&claims, &rows("2026-03-21T20:06:12Z", 15));

        check!(matched == HashMap::from([(1, 10), (2, 5)]));
    }

    #[test]
    fn a_row_a_whole_fold_away_or_more_is_out_of_reach() {
        let claims = [claim(1, "2026-05-01T12:00:00Z", 5)];
        let rows = [
            at("2026-05-01T04:00:00Z"),
            at("2026-05-01T20:00:00Z"),
            at("2026-05-01T04:00:01Z"),
            at("2026-05-01T19:59:59Z"),
        ];

        check!(allocate(&claims, &rows) == HashMap::from([(1, 2)]));
    }

    /// The row both could have folded in goes to the one whose reach ends
    /// first; the later row is then still the other's. Given to the later
    /// event, the first row would have left the earlier one with nothing.
    #[test]
    fn a_row_two_events_could_share_goes_to_the_one_that_ends_soonest() {
        let claims = [
            claim(1, "2026-05-01T00:00:00Z", 1),
            claim(2, "2026-05-01T10:00:00Z", 1),
        ];
        let rows = [at("2026-05-01T05:00:00Z"), at("2026-05-01T12:00:00Z")];

        check!(allocate(&claims, &rows) == HashMap::from([(1, 1), (2, 1)]));
    }

    #[test]
    fn rows_and_events_need_not_arrive_in_order() {
        let claims = [
            claim(2, "2026-05-01T10:00:00Z", 1),
            claim(1, "2026-05-01T00:00:00Z", 1),
        ];
        let rows = [at("2026-05-01T12:00:00Z"), at("2026-05-01T05:00:00Z")];

        check!(allocate(&claims, &rows) == HashMap::from([(1, 1), (2, 1)]));
    }
}
