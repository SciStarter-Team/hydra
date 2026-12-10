use anyhow::Error;
use std::collections::{BTreeSet, HashMap};

use indexmap::IndexSet;

use common::{
    insensitivestring::InsensitiveString, timestring::TimeString, transaction::Immediate,
};

use crate::local_time::{Clocks, TimeFormat};

use crate::choice::{ChoiceCheckboxes, ChoiceList, ChoiceValue};

pub mod admission;
pub mod all;
pub mod calendar;
pub mod description;
pub mod detail;
pub mod facebook;
pub mod field;
pub mod form;
pub mod location;
pub mod markdown;
pub mod part_of;
pub mod registration;
pub mod repeat;
pub mod rules;
pub mod schema_org;
pub mod session;
pub mod zone;

/// The most topics an event may pick, as orrery allows.
pub const TOPIC_LIMIT: usize = 3;

/// The most values an event may pick from `list`, or `None` for a list it
/// may pick any number from. Only its topics are limited.
pub fn pick_limit(list: ChoiceList) -> Option<usize> {
    match list {
        ChoiceList::Topic => Some(TOPIC_LIMIT),
        ChoiceList::EventFormat
        | ChoiceList::EventProgram
        | ChoiceList::EventVenue
        | ChoiceList::Activity
        | ChoiceList::Audience
        | ChoiceList::AudienceGroup => None,
    }
}

/// Why an event may not pick the `picked` distinct values of `list`, or
/// `None` when it may.
pub fn refuse_picks(list: ChoiceList, picked: usize) -> Option<String> {
    let limit = pick_limit(list)?;
    (picked > limit).then(|| {
        format!(
            "Choose no more than {limit} {}.",
            list.label().to_lowercase()
        )
    })
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct EventInstance {
    pub begin: TimeString,
    pub end: TimeString,
}

/// When the last of `instances` ends, after which the event is over; `None`
/// for an event with no dates.
pub fn last_end(instances: &[EventInstance]) -> Option<jiff::Timestamp> {
    instances
        .iter()
        .filter_map(|instance| instance.end.parse::<jiff::Timestamp>().ok())
        .max()
}

/// Push the condition an `event_instances` row under `alias` meets while it
/// is still to come or under way at `now`, introduced by ` AND `. An
/// instance whose stored end precedes its begin, as some imported ones do,
/// is over once both have passed.
pub fn push_unfinished(qb: &mut sqlx::QueryBuilder<sqlx::Sqlite>, alias: &str, now: TimeString) {
    qb.push(format!(" AND MAX({alias}.begin, {alias}.end) >= "));
    qb.push_bind(now);
}

/// The next session of each of the events `event_ids`: the first of its
/// dates not yet over, which may be under way, by event id. An event with no
/// date to come is left out.
pub async fn next_sessions<'e, E, I>(
    executor: E,
    event_ids: I,
) -> Result<HashMap<String, session::Session>, Error>
where
    E: sqlx::SqliteExecutor<'e>,
    I: IntoIterator,
    I::Item: AsRef<str>,
{
    let mut query = sqlx::QueryBuilder::<sqlx::Sqlite>::new(
        // With a single MIN() aggregate, SQLite takes the bare `i.end` from
        // the row holding the minimum: that session's own end.
        "SELECT i.event_id, MIN(i.begin), i.end FROM event_instances i WHERE i.event_id IN (",
    );
    let mut ids = query.separated(", ");
    let mut any = false;
    for id in event_ids {
        ids.push_bind(id.as_ref().to_string());
        any = true;
    }
    if !any {
        return Ok(HashMap::new());
    }
    query.push(")");
    push_unfinished(&mut query, "i", TimeString::now());
    query.push(" GROUP BY i.event_id");

    Ok(query
        .build_query_as::<(String, String, String)>()
        .fetch_all(executor)
        .await?
        .into_iter()
        .filter_map(|(event_id, begin, end)| {
            Some((event_id, session::Session::parse(&begin, &end)?))
        })
        .collect())
}

/// Whether an event card tells its event's date anywhere but its
/// [`date_banner`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CardDate {
    /// The card tells it elsewhere too, so screen readers skip the banner.
    Elsewhere,
    /// The banner is the only place the card tells it.
    BannerOnly,
}

/// The banner over an event card's image naming the day its `session`, the
/// next, begins ("APR 15", no year, Darlene's mockup), on its venue's
/// clocks, `zone`, or the viewer's when it has none, as every other date of
/// the event is told, or the first of an all-day session's days, which are
/// the same on every reader's; nothing for an event with no date to come.
/// The card's image link is what it is placed in.
pub fn date_banner(
    session: Option<&session::Session>,
    zone: Option<&jiff::tz::TimeZone>,
    card: CardDate,
) -> String {
    let Some(session) = session else {
        return String::new();
    };
    let time = session.first_day(TimeFormat::MonthDay, Clocks::of(zone));
    let hidden = match card {
        CardDate::Elsewhere => r#" aria-hidden="true""#,
        CardDate::BannerOnly => "",
    };
    format!(r#"<span class="event-date-banner"{hidden}>{time}</span>"#)
}

/// The dates of the event `event_id`, in date order.
pub async fn read_instances<'e, E>(
    executor: E,
    event_id: &str,
) -> Result<Box<[EventInstance]>, Error>
where
    E: sqlx::SqliteExecutor<'e>,
{
    sqlx::query!(
        r#"SELECT "begin", "end" FROM event_instances WHERE event_id = ? ORDER BY "begin""#,
        event_id
    )
    .fetch_all(executor)
    .await?
    .into_iter()
    .map(|row| {
        Ok(EventInstance {
            begin: TimeString::try_from(row.begin)
                .map_err(|e| anyhow::anyhow!("Invalid begin TimeString: {e}"))?,
            end: TimeString::try_from(row.end)
                .map_err(|e| anyhow::anyhow!("Invalid end TimeString: {e}"))?,
        })
    })
    .collect()
}

/// Replace the tags of the event `event_id` with `tags`, within `tx`, in
/// their order, which [`read_tags`] reads them back in.
pub async fn write_tags(
    tx: &mut Immediate,
    event_id: &str,
    tags: &IndexSet<InsensitiveString>,
) -> Result<(), Error> {
    sqlx::query!(r#"DELETE FROM event_tags WHERE event_id = ?"#, event_id)
        .execute(&mut *tx)
        .await?;
    for tag in tags {
        let tag = tag.as_ref();
        sqlx::query!(
            r#"INSERT INTO event_tags (event_id, tag) VALUES (?, ?)"#,
            event_id,
            tag
        )
        .execute(&mut *tx)
        .await?;
    }
    Ok(())
}

/// The tags of the event `event_id`, in the order they were written.
pub async fn read_tags<'e, E: sqlx::SqliteExecutor<'e>>(
    executor: E,
    event_id: &str,
) -> Result<IndexSet<InsensitiveString>, Error> {
    Ok(sqlx::query_scalar!(
        "SELECT tag FROM event_tags WHERE event_id = ? ORDER BY rowid",
        event_id
    )
    .fetch_all(executor)
    .await?
    .into_iter()
    .map(InsensitiveString::from)
    .collect())
}

/// Replace the projects people take part in the event `event_id` through
/// with `projects`, within `tx`, in their order, which [`read_projects`]
/// reads them back in. A project named twice is kept where it's first named.
pub async fn write_projects(
    tx: &mut Immediate,
    event_id: &str,
    projects: &[ulid::Ulid],
) -> Result<(), Error> {
    sqlx::query!(r#"DELETE FROM event_projects WHERE event_id = ?"#, event_id)
        .execute(&mut *tx)
        .await?;
    let once: IndexSet<&ulid::Ulid> = projects.iter().collect();
    for (position, project_id) in once.into_iter().enumerate() {
        let project_id = project_id.to_string();
        let position = position as i64;
        sqlx::query!(
            r#"INSERT INTO event_projects (event_id, project_id, position) VALUES (?, ?, ?)"#,
            event_id,
            project_id,
            position
        )
        .execute(&mut *tx)
        .await?;
    }
    Ok(())
}

/// The projects people take part in the event `event_id` through, in the
/// order they were picked.
pub async fn read_projects<'e, E: sqlx::SqliteExecutor<'e>>(
    executor: E,
    event_id: &str,
) -> Result<Vec<ulid::Ulid>, Error> {
    sqlx::query_scalar!(
        r#"SELECT project_id FROM event_projects WHERE event_id = ? ORDER BY position"#,
        event_id
    )
    .fetch_all(executor)
    .await?
    .into_iter()
    .map(|id| {
        id.parse()
            .map_err(|e| anyhow::anyhow!("Invalid project ULID {id:?}: {e}"))
    })
    .collect()
}

/// Replace the dates of the event `event_id` with `instances`, within `tx`.
pub async fn write_instances(
    tx: &mut Immediate,
    event_id: &str,
    instances: &[EventInstance],
) -> Result<(), Error> {
    sqlx::query!(
        r#"DELETE FROM event_instances WHERE event_id = ?"#,
        event_id
    )
    .execute(&mut *tx)
    .await?;

    for instance in instances {
        let (first_day, last_day) = session_days(&instance.begin, &instance.end);
        sqlx::query!(
            r#"INSERT INTO event_instances ("event_id", "begin", "end", "first_day", "last_day", "days_settled")
               VALUES (?, ?, ?, ?, ?, 1)"#,
            event_id,
            instance.begin,
            instance.end,
            first_day,
            last_day,
        )
        .execute(&mut *tx)
        .await?;
    }

    Ok(())
}

/// The first and last of the days of the session from `begin` to `end`, as
/// `event_instances` stores them: dates for an all-day session, none for
/// one held at given hours (or whose times can't be read).
fn session_days(begin: &str, end: &str) -> (Option<String>, Option<String>) {
    match session::Session::parse(begin, end).and_then(|session| session.days()) {
        Some(days) => (Some(days.first.to_string()), Some(days.last.to_string())),
        None => (None, None),
    }
}

/// Write the days of every session in `event_instances` not yet settled:
/// those stored before the table kept them. Returns how many were.
pub async fn settle_session_days(pool: &sqlx::SqlitePool) -> Result<usize, Error> {
    let unsettled = sqlx::query!(
        r#"SELECT rowid AS "rowid!: i64", "begin", "end" FROM event_instances WHERE days_settled = 0"#
    )
    .fetch_all(pool)
    .await?;

    let mut tx = Immediate::begin_with_retry(pool, None, None).await?;
    for row in &unsettled {
        let (first_day, last_day) = session_days(&row.begin, &row.end);
        sqlx::query!(
            r#"UPDATE event_instances SET first_day = ?, last_day = ?, days_settled = 1
               WHERE rowid = ? AND "begin" = ? AND "end" = ?"#,
            first_day,
            last_day,
            row.rowid,
            row.begin,
            row.end,
        )
        .execute(&mut tx)
        .await?;
    }
    tx.commit().await?;
    Ok(unsettled.len())
}

#[derive(Clone, Copy, Default, Debug, sqlx::Type, serde::Serialize, serde::Deserialize)]
pub enum EventStatus {
    #[default]
    Active,
    Cancelled,
    Expired,
}

/// What the event forms say under the question of `list`, if anything: how
/// to choose, with how many topics may be. Who it's for is asked as a whole
/// ([`crate::audience::form`]).
pub fn choice_help(list: ChoiceList) -> Option<&'static str> {
    match list {
        ChoiceList::Topic => Some(TOPIC_HELP),
        ChoiceList::EventFormat | ChoiceList::EventProgram => Some("Select all that apply."),
        ChoiceList::EventVenue
        | ChoiceList::Activity
        | ChoiceList::Audience
        | ChoiceList::AudienceGroup => None,
    }
}

/// The guidance over an event's topics, which says how many it may have.
const TOPIC_HELP: &str = "Choose up to three topics that best describe your event.";

/// Whether the event forms take one answer from `list`, or none: the kind of
/// venue. An event saved with several shows, and is saved with, the first
/// ([`first_offered`]).
pub fn one_answer(list: ChoiceList) -> bool {
    list == ChoiceList::EventVenue
}

/// What the event forms ask of `list`: its question, and, unless the help
/// under it says how to choose, how many may be picked from it ("Topics (up
/// to 3)").
pub fn choice_legend(list: ChoiceList) -> std::borrow::Cow<'static, str> {
    let question = list.heading();
    match pick_limit(list) {
        _ if choice_help(list).is_some() => question.into(),
        _ if one_answer(list) => question.into(),
        Some(limit) => crate::choice::limited_heading(question, Some(limit)),
        None => format!("{question} (choose any)").into(),
    }
}

/// Whether an event must pick from `list` ([`rules::topics`]): its topics.
pub fn choice_required(list: ChoiceList) -> bool {
    list == ChoiceList::Topic
}

/// Checkboxes for picking from `values` of `list` as the event forms'
/// `field`, with `picked` ticked, under the list's question, marked when the
/// event must pick from it, and how many may be picked.
pub fn choice_checkboxes(
    field: &'static str,
    list: ChoiceList,
    values: Vec<ChoiceValue>,
    picked: &[String],
) -> ChoiceCheckboxes {
    ChoiceCheckboxes::new(
        field,
        values,
        picked.iter().cloned().collect(),
        pick_limit(list),
    )
    .with_legend(choice_legend(list))
    .with_help(choice_help(list))
    .required(choice_required(list))
}

/// The first of `picked`, slugs of `list` an event is saved with, in the
/// order the event forms offer them ([`ChoiceValue::offered`]): what a form
/// asking for one answer shows of an event saved with several, and saves.
pub async fn first_offered(
    list: ChoiceList,
    picked: &BTreeSet<String>,
) -> Result<Option<String>, Error> {
    Ok(ChoiceValue::offered(list, picked)
        .await?
        .into_iter()
        .map(|value| value.slug)
        .find(|slug| picked.contains(slug)))
}

#[cfg(test)]
mod tests {
    use assert2::check;

    use super::*;

    /// An event's tags are read back in the order they were given, as
    /// orrery keeps them, however often they're written.
    #[tokio::test]
    async fn tags_keep_the_order_they_were_given() {
        let pool = crate::test_db::database(None).await;
        let tags = |names: &[&str]| -> IndexSet<InsensitiveString> {
            names
                .iter()
                .map(|&name| InsensitiveString::from(name))
                .collect()
        };

        for given in [&["ocean", "birds", "Animals"][..], &["zebra", "ocean"]] {
            let mut tx = Immediate::begin(&pool).await.unwrap();
            write_tags(&mut tx, "hike", &tags(given)).await.unwrap();
            tx.commit().await.unwrap();

            let read: Vec<String> = read_tags(&pool, "hike")
                .await
                .unwrap()
                .iter()
                .map(|tag| tag.to_string())
                .collect();
            check!(read == given);
        }
    }

    /// A session of an hour from `begin`.
    fn evening(begin: &str) -> session::Session {
        let begin: jiff::Timestamp = begin.parse().unwrap();
        session::Session {
            begin,
            end: begin + jiff::SignedDuration::from_hours(1),
        }
    }

    #[test]
    fn an_all_day_sessions_banner_names_its_first_day_for_everyone() {
        let los_angeles = jiff::tz::TimeZone::get("America/Los_Angeles").unwrap();
        // All day Sunday in New York, which is Saturday evening in Los Angeles.
        let sunday =
            session::Session::parse("2026-12-20T05:00:00Z", "2026-12-21T04:59:00Z").unwrap();
        let banner = date_banner(Some(&sunday), Some(&los_angeles), CardDate::Elsewhere);

        check!(
            banner.contains(r#"<time datetime="2026-12-20" data-format="month-day">DEC 20</time>"#)
        );
        check!(!banner.contains("data-zone"));
    }

    #[test]
    fn the_date_banner_names_the_day_on_the_venues_clocks() {
        let los_angeles = jiff::tz::TimeZone::get("America/Los_Angeles").unwrap();

        // Two in the morning in London is still the evening before in Los
        // Angeles.
        let banner = date_banner(
            Some(&evening("2027-04-16T02:00:00Z")),
            Some(&los_angeles),
            CardDate::Elsewhere,
        );

        check!(banner.starts_with(r#"<span class="event-date-banner" aria-hidden="true"><time "#));
        check!(banner.contains(r#"data-format="month-day""#));
        check!(banner.contains(r#"data-zone="America/Los_Angeles""#));
        check!(banner.contains(">APR 15</time>"));
    }

    #[test]
    fn a_banner_that_is_the_cards_only_date_is_read_out() {
        let banner = date_banner(
            Some(&evening("2027-04-16T02:00:00Z")),
            None,
            CardDate::BannerOnly,
        );

        check!(!banner.contains("aria-hidden"));
        // On the viewer's clocks, which only the browser knows.
        check!(!banner.contains("data-zone="));
        check!(banner.contains(">APR 16</time>"));
    }

    #[test]
    fn an_event_with_no_date_to_come_has_no_banner() {
        check!(date_banner(None, None, CardDate::Elsewhere).is_empty());
    }

    #[test]
    fn the_topic_guidance_says_how_many_topics_may_be_picked() {
        // The guidance spells the limit out in words, so the two change
        // together.
        check!(TOPIC_LIMIT == 3);
        check!(TOPIC_HELP.contains("up to three topics"));
    }
}
