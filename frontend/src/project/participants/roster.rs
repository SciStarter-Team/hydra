//! A project's participants as the Volunteer Manager lists them: a page of
//! those the filters choose, in the order asked for, with what each of the
//! services that holds something of them holds.
//!
//! The user service filters the roster, and sorts it by what it holds. The
//! other orders are by what other services hold: when each last took part
//! and how much (the log service), and when the project last wrote to them
//! (the forum service). For those, everyone the filters choose is gathered
//! from all three, a page at a time, as orrery's single query does it, and
//! sorted here.

use anyhow::Error;
use common::{
    message::participants::{
        ContactedRequest, ContributionsRequest, ContributorsRequest, LastContacted,
        LastContactedRequest, Participant, ParticipantContributions, ParticipantKind,
        RosterAmongRequest, RosterEntry, RosterFilters, RosterMatchingRequest, RosterRequest,
        RosterResponse, RosterSort, SortOrder,
    },
    service::request,
};
use jiff::Timestamp;
use serde::Deserialize;
use std::{cmp::Ordering, collections::HashMap};
use ulid::Ulid;

/// How many participants a page lists.
pub const PAGE_SIZE: u32 = 50;

/// How many of everyone a page of a gathering feed brings.
const FEED_PAGE: u32 = 5000;

/// What the list is in order of.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum SortBy {
    Name,
    Relation,
    #[default]
    Since,
    LastActive,
    Contacted,
    Contributions,
    Consent,
    Starred,
}

impl SortBy {
    pub fn key(self) -> &'static str {
        match self {
            SortBy::Name => "name",
            SortBy::Relation => "relation",
            SortBy::Since => "since",
            SortBy::LastActive => "last-active",
            SortBy::Contacted => "contacted",
            SortBy::Contributions => "contributions",
            SortBy::Consent => "consent",
            SortBy::Starred => "starred",
        }
    }

    /// The order first shown: words from A, everything else most (or most
    /// recent) first.
    pub fn natural(self) -> SortOrder {
        match self {
            SortBy::Name | SortBy::Relation => SortOrder::Ascending,
            _ => SortOrder::Descending,
        }
    }

    /// The order as the user service sorts by it, if it holds it.
    fn on_roster(self) -> Option<RosterSort> {
        match self {
            SortBy::Name => Some(RosterSort::Name),
            SortBy::Relation => Some(RosterSort::Kind),
            SortBy::Since => Some(RosterSort::Since),
            SortBy::Consent => Some(RosterSort::Consent),
            SortBy::Starred => Some(RosterSort::Starred),
            SortBy::LastActive | SortBy::Contacted | SortBy::Contributions => None,
        }
    }
}

/// A participant, as the list shows them.
#[derive(Debug, Clone)]
pub struct Row {
    pub participant: Participant,

    /// When they last took part: for someone who joined, their last
    /// contribution, if any; otherwise [`Participant::activity`].
    pub last_active: String,
    pub contacted: Option<String>,
    pub contributions: i64,
}

/// A page of participants, and how many the filters choose in all.
pub struct Page {
    pub rows: Vec<Row>,
    pub matching: u32,
}

/// Page `page` (from 0) of project `project_id`'s participants that
/// `filters` choose, by `sort` in `order`.
pub async fn page(
    project_id: Ulid,
    filters: &RosterFilters,
    sort: SortBy,
    order: SortOrder,
    page: u32,
) -> Result<Page, Error> {
    let (participants, matching) = match sort.on_roster() {
        Some(roster_sort) => {
            let roster: RosterResponse = request(
                "user.roster.list",
                RosterRequest {
                    project_id,
                    filters: filters.clone(),
                    sort: roster_sort,
                    order,
                    offset: page * PAGE_SIZE,
                    limit: PAGE_SIZE,
                },
            )
            .await?;
            (roster.participants, roster.total)
        }
        None => {
            let (ids, matching) = sorted_elsewhere(project_id, filters, sort, order, page).await?;
            (among(project_id, &ids).await?, matching)
        }
    };

    Ok(Page {
        rows: rows(project_id, participants).await?,
        matching,
    })
}

/// The ids of page `page` of those `filters` choose, by `sort` (one the
/// user service doesn't hold) in `order`, and how many it chooses.
async fn sorted_elsewhere(
    project_id: Ulid,
    filters: &RosterFilters,
    sort: SortBy,
    order: SortOrder,
    page: u32,
) -> Result<(Vec<Ulid>, u32), Error> {
    let entries = everyone_matching(project_id, filters).await?;
    let keys: HashMap<Ulid, Key> = match sort {
        SortBy::Contacted => all_contacted(project_id)
            .await?
            .into_iter()
            .map(|c| (c.user_id, Key::Time(c.when.parse().ok())))
            .collect(),
        _ => {
            let contributed = all_contributions(project_id).await?;
            entries
                .iter()
                .map(|entry| {
                    let mine = contributed.get(&entry.user_id);
                    let key = match sort {
                        SortBy::Contributions => Key::Count(mine.map_or(0, |c| c.contributions)),
                        _ => Key::Time(last_active(entry.kind, &entry.activity, mine).parse().ok()),
                    };
                    (entry.user_id, key)
                })
                .collect()
        }
    };

    let mut ranked: Vec<(Ulid, &Key)> = entries
        .iter()
        .map(|entry| {
            (
                entry.user_id,
                keys.get(&entry.user_id).unwrap_or(&Key::None),
            )
        })
        .collect();
    ranked.sort_by(|(a_id, a), (b_id, b)| a.cmp_in(b, order).then(a_id.cmp(b_id)));

    let matching = ranked.len() as u32;
    let ids = ranked
        .into_iter()
        .skip((page * PAGE_SIZE) as usize)
        .take(PAGE_SIZE as usize)
        .map(|(id, _)| id)
        .collect();
    Ok((ids, matching))
}

/// What a participant is sorted by, when it isn't the user service's.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Key {
    Time(Option<Timestamp>),
    Count(i64),
    None,
}

impl Key {
    /// This against `other`, in `order`, with nothing to sort by last
    /// either way, as orrery's `NULLS LAST`.
    fn cmp_in(&self, other: &Key, order: SortOrder) -> Ordering {
        let value = |key: &Key| match key {
            Key::Time(Some(time)) => Some(Value::Time(*time)),
            Key::Count(count) => Some(Value::Count(*count)),
            Key::Time(None) | Key::None => None,
        };
        match (value(self), value(other)) {
            (Some(a), Some(b)) => match order {
                SortOrder::Ascending => a.cmp(&b),
                SortOrder::Descending => b.cmp(&a),
            },
            (Some(_), None) => Ordering::Less,
            (None, Some(_)) => Ordering::Greater,
            (None, None) => Ordering::Equal,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Value {
    Time(Timestamp),
    Count(i64),
}

/// When someone last took part: for someone who joined, their last
/// contribution, if they've made one; otherwise when their join or save
/// last changed, `activity`.
fn last_active<'a>(
    kind: ParticipantKind,
    activity: &'a str,
    contributed: Option<&'a ParticipantContributions>,
) -> &'a str {
    match (kind, contributed) {
        (ParticipantKind::Joined, Some(contributed)) => &contributed.last,
        _ => activity,
    }
}

/// Everyone on project `project_id`'s roster that `filters` choose.
pub async fn everyone_matching(
    project_id: Ulid,
    filters: &RosterFilters,
) -> Result<Vec<RosterEntry>, Error> {
    gather(
        |after| {
            request::<Vec<RosterEntry>>(
                "user.roster.matching",
                RosterMatchingRequest {
                    project_id,
                    filters: filters.clone(),
                    after,
                    limit: FEED_PAGE,
                },
            )
        },
        |entry| entry.user_id,
    )
    .await
}

/// What everyone has contributed to project `project_id`, by who.
async fn all_contributions(
    project_id: Ulid,
) -> Result<HashMap<Ulid, ParticipantContributions>, Error> {
    let all = gather(
        |after| {
            request::<Vec<ParticipantContributions>>(
                "log.project_contributors",
                ContributorsRequest {
                    project_id,
                    after,
                    limit: FEED_PAGE,
                },
            )
        },
        |c| c.user_id,
    )
    .await?;
    Ok(all.into_iter().map(|c| (c.user_id, c)).collect())
}

/// When project `project_id` last wrote to everyone it has written to.
async fn all_contacted(project_id: Ulid) -> Result<Vec<LastContacted>, Error> {
    gather(
        |after| {
            request::<Vec<LastContacted>>(
                "forum.messaging.contacted",
                ContactedRequest {
                    from_id: project_id,
                    after,
                    limit: FEED_PAGE,
                },
            )
        },
        |c| c.user_id,
    )
    .await
}

/// Every page of a feed paged by user, `fetch` bringing the page after a
/// user, whom `user` finds in each item.
async fn gather<T, F, Fut>(fetch: F, user: impl Fn(&T) -> Ulid) -> Result<Vec<T>, Error>
where
    F: Fn(Option<Ulid>) -> Fut,
    Fut: Future<Output = Result<Vec<T>, Error>>,
{
    let mut all = Vec::new();
    let mut after = None;
    loop {
        let page = fetch(after).await?;
        let last = page.len() < FEED_PAGE as usize;
        after = page.last().map(&user);
        all.extend(page);
        if last || after.is_none() {
            return Ok(all);
        }
    }
}

/// Those of `user_ids` on project `project_id`'s roster, in the order
/// asked about.
pub async fn among(project_id: Ulid, user_ids: &[Ulid]) -> Result<Vec<Participant>, Error> {
    if user_ids.is_empty() {
        return Ok(Vec::new());
    }
    let found: Vec<Participant> = request(
        "user.roster.among",
        RosterAmongRequest {
            project_id,
            user_ids: user_ids.to_vec(),
        },
    )
    .await?;
    let mut found: HashMap<Ulid, Participant> = found.into_iter().map(|p| (p.user_id, p)).collect();
    Ok(user_ids.iter().filter_map(|id| found.remove(id)).collect())
}

/// `participants`, with what the other services hold of each.
async fn rows(project_id: Ulid, participants: Vec<Participant>) -> Result<Vec<Row>, Error> {
    let user_ids: Vec<Ulid> = participants.iter().map(|p| p.user_id).collect();
    if user_ids.is_empty() {
        return Ok(Vec::new());
    }

    let (contributions, contacted) = tokio::try_join!(
        request::<Vec<ParticipantContributions>>(
            "log.project_participants",
            ContributionsRequest {
                project_id,
                user_ids: user_ids.clone(),
            },
        ),
        request::<Vec<LastContacted>>(
            "forum.messaging.last_contacted",
            LastContactedRequest {
                from_id: project_id,
                to_ids: user_ids,
            },
        ),
    )?;
    let contributions: HashMap<Ulid, ParticipantContributions> =
        contributions.into_iter().map(|c| (c.user_id, c)).collect();
    let mut contacted: HashMap<Ulid, String> =
        contacted.into_iter().map(|c| (c.user_id, c.when)).collect();

    Ok(participants
        .into_iter()
        .map(|participant| {
            let mine = contributions.get(&participant.user_id);
            Row {
                last_active: last_active(participant.kind, &participant.activity, mine).to_string(),
                contacted: contacted.remove(&participant.user_id),
                contributions: mine.map_or(0, |c| c.contributions),
                participant,
            }
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use assert2::check;

    use super::*;

    fn time(at: &str) -> Key {
        Key::Time(Some(at.parse().unwrap()))
    }

    #[test]
    fn nothing_to_sort_by_comes_last_either_way() {
        let earlier = time("2026-01-01T00:00:00Z");
        let later = time("2026-02-01T00:00:00Z");
        let mut keys = vec![&Key::None, &earlier, &later];

        keys.sort_by(|a, b| a.cmp_in(b, SortOrder::Descending));
        check!(keys == [&later, &earlier, &Key::None]);

        keys.sort_by(|a, b| a.cmp_in(b, SortOrder::Ascending));
        check!(keys == [&earlier, &later, &Key::None]);
    }

    #[test]
    fn someone_who_joined_was_last_active_when_they_last_contributed() {
        let contributed = ParticipantContributions {
            user_id: Ulid::nil(),
            contributions: 3,
            last: "2026-05-01T00:00:00Z".into(),
        };
        let activity = "2026-01-01T00:00:00Z";

        check!(
            last_active(ParticipantKind::Joined, activity, Some(&contributed)) == contributed.last
        );
        check!(last_active(ParticipantKind::Joined, activity, None) == activity);
        check!(last_active(ParticipantKind::Saved, activity, Some(&contributed)) == activity);
    }

    #[test]
    fn each_order_is_sorted_by_whoever_holds_it() {
        check!(SortBy::Name.on_roster() == Some(RosterSort::Name));
        check!(SortBy::Starred.on_roster() == Some(RosterSort::Starred));
        check!(SortBy::LastActive.on_roster() == None);
        check!(SortBy::Contacted.on_roster() == None);
        check!(SortBy::Contributions.on_roster() == None);
        check!(SortBy::Since.natural() == SortOrder::Descending);
        check!(SortBy::Name.natural() == SortOrder::Ascending);
    }
}
