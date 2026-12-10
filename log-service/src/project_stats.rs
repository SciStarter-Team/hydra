//! Each project's stats page (`log.project_stats`), as of now, by UTC day.
//!
//! What a project is compared with -- the median, mean, maximum and
//! percentile of every project's figure -- is the same for every project and
//! costs a pass over every log to work out, so it is worked out once a day
//! for all of them ([`snapshot`]), along with each project's own totals and
//! last 90 days, through the day before. A request reads a handful of
//! indexed rows of the snapshot, adds what has been logged about the project
//! since ([`live`]), and asks the user service for the project's saves,
//! joins and answers as they stand.
//!
//! Who viewed the page, and every project's figures it is compared with,
//! stay as the snapshot worked them out, as orrery works its audience out
//! once a day.

mod live;
pub mod snapshot;

use std::{
    collections::{BTreeMap, HashMap, HashSet},
    sync::Arc,
    time::Duration,
};

use anyhow::{Context, Result};
use common::{
    message::participants::{ContributionsRequest, ContributorsRequest, ParticipantContributions},
    message::project_stats::{
        AgeGroup, Audience, ClickedThrough, Comparison, DayCounts, DayTally, Feedback, FirstClick,
        Gender, Measure, MeasureStats, ProjectFigures, ProjectFiguresRequest, ProjectSlugs,
        ProjectStats, ProjectStatsRequest, ProjectStatsResponse, ShareStats, Window,
    },
    service::{decode_structured_message, request},
    shared::db,
};
use datafusion::{arrow::array::Array, prelude::SessionContext};
use jiff::{Timestamp, ToSpan, civil::Date, tz::TimeZone};
use log_service::Database;
use tokio_util::sync::CancellationToken;
use ulid::Ulid;

use snapshot::{DAYS_KEPT, Series, Tallies};

/// The UTC hour the snapshot is rebuilt at, once the day before has ended
/// and the hourly syncs have had time to bring in the end of it.
const HOUR: i8 = 2;

/// How long a failed build waits before it is tried again.
const RETRY: Duration = Duration::from_secs(60 * 60);

/// The measures the page shows, and the windows it shows each over.
const SHOWN: [(Measure, &[Window]); 5] = [
    (Measure::Views, &[Window::AllTime, Window::Last30]),
    (Measure::Visits, &[Window::AllTime, Window::Last30]),
    (Measure::Saves, &[Window::AllTime, Window::Last30]),
    (Measure::Joins, &[Window::AllTime, Window::Last30]),
    (
        Measure::Contributions,
        &[Window::AllTime, Window::Last7, Window::Last30],
    ),
];

/// The windows shares are shown over.
const SHARE_WINDOWS: [Window; 2] = [Window::AllTime, Window::Last30];

/// How many other projects the audience panel names.
const ALSO_VIEWED: i64 = 10;

/// Keep the snapshot current: build it now if it does not count yesterday,
/// then again after each day ends.
pub async fn run_daily(database: Arc<Database>, cancellation_token: CancellationToken) {
    loop {
        let now = Timestamp::now();

        let wait = match stale(now).await {
            Ok(false) => until_next_build(now),
            // A build takes minutes, and only reads until it writes the
            // snapshot in one transaction at its end, so shutdown abandons
            // it rather than waiting: a build dropped mid-write rolls back,
            // and the next start builds again.
            Ok(true) => tokio::select! {
                built = snapshot::build(&database.context(), now) => match built {
                    Ok(()) => {
                        println!("Project stats snapshot built");
                        until_next_build(Timestamp::now())
                    }
                    Err(e) => {
                        eprintln!("Building the project stats snapshot failed: {e:#}");
                        RETRY
                    }
                },
                _ = cancellation_token.cancelled() => {
                    println!("Project stats snapshot build abandoned for shutdown");
                    return;
                }
            },
            Err(e) => {
                eprintln!("Reading the project stats snapshot failed: {e:#}");
                RETRY
            }
        };

        tokio::select! {
            _ = tokio::time::sleep(wait) => {}
            _ = cancellation_token.cancelled() => {
                println!("Project stats snapshot cancelled, exiting gracefully");
                return;
            }
        }
    }
}

/// Whether the snapshot does not yet count the last whole day as of `now`.
async fn stale(now: Timestamp) -> Result<bool> {
    let through = sqlx::query_scalar!(r#"SELECT "through" FROM "project_stats_snapshot""#)
        .fetch_optional(db())
        .await?;

    let due = snapshot::through_for(now)?.to_string();

    Ok(through.is_none_or(|through| through < due))
}

/// How long from `now` until the next build is due.
fn until_next_build(now: Timestamp) -> Duration {
    let today = now.to_zoned(TimeZone::UTC).date();
    let due = |date: Date| {
        date.at(HOUR, 0, 0, 0)
            .to_zoned(TimeZone::UTC)
            .map(|zoned| zoned.timestamp())
    };

    let next = match due(today) {
        Ok(at) if at > now => Ok(at),
        _ => today.tomorrow().and_then(due),
    };

    next.ok()
        .and_then(|next| Duration::try_from(next.duration_since(now)).ok())
        .unwrap_or(RETRY)
}

/// The snapshot's last day, if there is a snapshot yet.
async fn snapshot_through() -> Result<Option<(String, Date)>> {
    let snapshot = sqlx::query!(r#"SELECT "built", "through" FROM "project_stats_snapshot""#)
        .fetch_optional(db())
        .await?;
    snapshot
        .map(|snapshot| Ok((snapshot.built, snapshot.through.parse()?)))
        .transpose()
}

/// Today, the UTC day the figures are as of.
fn today() -> Date {
    Timestamp::now().to_zoned(TimeZone::UTC).date()
}

/// The log service's DataFusion context.
fn context() -> Result<SessionContext> {
    Ok(crate::DATABASE
        .read()
        .as_ref()
        .context("the database is not open")?
        .context()
        .clone())
}

pub async fn handle_project_stats(
    req: &async_nats::service::Request,
) -> Result<ProjectStatsResponse> {
    let asked: ProjectStatsRequest = decode_structured_message(req.message.clone())?;

    let Some((built, through)) = snapshot_through().await? else {
        return Ok(ProjectStatsResponse::Pending);
    };

    let today = today();
    let project_id = asked.project_id;
    let project = ProjectSlugs {
        project_id,
        published: true,
        slugs: asked.slugs,
    };
    let since = live::since(&context()?, db(), project, through, today).await?;

    let figures: ProjectFigures = request(
        "user.stats.project",
        ProjectFiguresRequest {
            project_id,
            from_day: snapshot::first_day(today, DAYS_KEPT)?.to_string(),
            answered_from: through.tomorrow()?.to_string(),
            visitors: since.visitors.keys().map(|(_, user)| *user).collect(),
        },
    )
    .await
    .context("reading the project's saves and joins")?;

    let id = project_id.to_string();
    let mut counted = kept(&id, today).await?;
    add_since(&mut counted, &since);
    counted.insert(Series::Measure(Measure::Saves), Counted::of(&figures.saves));
    counted.insert(Series::Measure(Measure::Joins), Counted::of(&figures.joins));

    let unsaid = unsaid(db(), &id, &figures, &since).await?;

    Ok(ProjectStatsResponse::Ready(Box::new(
        Page {
            today,
            counted,
            distributions: distributions().await?,
        }
        .stats(
            built,
            Feedback {
                joined: figures.joins.total,
                did_not_join: figures.did_not_join,
                unsaid,
                reasons: figures.reasons,
            },
            audience(&id, today).await?,
        )?,
    )))
}

/// One series of a project's counts: all told, and on each day of the last
/// [`DAYS_KEPT`] that had any.
#[derive(Debug, Default, Clone, PartialEq)]
struct Counted {
    all_time: i64,
    by_day: BTreeMap<String, i64>,
}

impl Counted {
    fn of(tally: &DayTally) -> Counted {
        Counted {
            all_time: tally.total,
            by_day: tally.by_day.iter().cloned().collect(),
        }
    }

    fn add(&mut self, day: &str, n: i64) {
        if n != 0 {
            *self.by_day.entry(day.to_string()).or_default() += n;
        }
    }

    fn on(&self, day: &str) -> i64 {
        self.by_day.get(day).copied().unwrap_or(0)
    }

    /// The count over `window`, ending `today`.
    fn over(&self, window: Window, today: Date) -> Result<i64> {
        let Some(days) = window.days() else {
            return Ok(self.all_time);
        };
        let (first, last) = (
            snapshot::first_day(today, i64::from(days))?.to_string(),
            today.to_string(),
        );
        Ok(self.by_day.range(first..=last).map(|(_, n)| n).sum())
    }
}

/// What the snapshot keeps of the project's own counts: each series all
/// told, and each day of the last [`DAYS_KEPT`] ending `today` that it
/// counts.
async fn kept(project_id: &str, today: Date) -> Result<HashMap<Series, Counted>> {
    let first_day = snapshot::first_day(today, DAYS_KEPT)?.to_string();
    let mut counted: HashMap<Series, Counted> = HashMap::new();

    let totals = sqlx::query!(
        r#"SELECT "series", "total" FROM "project_stats_totals"
           WHERE "project_id" = ? AND "span" = 'all_time'"#,
        project_id,
    )
    .fetch_all(db())
    .await?;
    for row in totals {
        if let Some(series) = Series::of_key(&row.series) {
            counted.entry(series).or_default().all_time += row.total;
        }
    }

    let days = sqlx::query!(
        r#"SELECT "day", "views", "visits", "contributions" FROM "project_stats_days"
           WHERE "project_id" = ? AND "day" >= ?"#,
        project_id,
        first_day,
    )
    .fetch_all(db())
    .await?;
    for row in days {
        for (measure, n) in [
            (Measure::Views, row.views),
            (Measure::Visits, row.visits),
            (Measure::Contributions, row.contributions),
        ] {
            counted
                .entry(Series::Measure(measure))
                .or_default()
                .add(&row.day, n);
        }
    }

    let share_days = sqlx::query!(
        r#"SELECT "platform", "day", "shares" FROM "project_stats_share_days"
           WHERE "project_id" = ? AND "day" >= ?"#,
        project_id,
        first_day,
    )
    .fetch_all(db())
    .await?;
    for row in share_days {
        counted
            .entry(Series::Share(row.platform))
            .or_default()
            .add(&row.day, row.shares);
    }

    Ok(counted)
}

/// Add to `counted` what has been logged since the snapshot: the days after
/// the snapshot's last, which it holds none of.
fn add_since(counted: &mut HashMap<Series, Counted>, since: &Tallies) {
    for ((series, _), tally) in &since.totals {
        counted.entry(series.clone()).or_default().all_time += tally.all_time;
    }

    for ((_, day), counts) in &since.days {
        for (measure, n) in [
            (Measure::Views, counts.views),
            (Measure::Visits, counts.visits),
            (Measure::Contributions, counts.contributions),
        ] {
            counted
                .entry(Series::Measure(measure))
                .or_default()
                .add(day, n);
        }
    }

    for ((_, platform, day), shares) in &since.share_days {
        counted
            .entry(Series::Share(platform.clone()))
            .or_default()
            .add(day, *shares);
    }
}

/// How many of those who clicked through to the project's site haven't
/// joined it or said they didn't: those the snapshot found hadn't, less
/// those who have answered since; and those who first clicked through
/// since, less those who have answered.
async fn unsaid(
    pool: &sqlx::SqlitePool,
    project_id: &str,
    figures: &ProjectFigures,
    since: &Tallies,
) -> Result<i64> {
    let answered_since = serde_json::to_string(&figures.answered_since)?;
    let still_unsaid = sqlx::query_scalar!(
        r#"SELECT COUNT(*) AS "count!: i64" FROM "project_stats_visitors"
           WHERE "project_id" = ? AND "answered" = 0
             AND "user_id" NOT IN (SELECT "value" FROM json_each(?))"#,
        project_id,
        answered_since,
    )
    .fetch_one(pool)
    .await?;

    let answered: HashSet<Ulid> = figures.answered.iter().copied().collect();
    let newly_unsaid = since
        .visitors
        .keys()
        .filter(|(_, user)| !answered.contains(user))
        .count() as i64;

    Ok(still_unsaid + newly_unsaid)
}

/// What every project that has any of each series has of it over each
/// span, as of the snapshot, ascending.
async fn distributions() -> Result<HashMap<(String, String), Vec<f64>>> {
    sqlx::query!(r#"SELECT "series", "span", "sorted_values" FROM "project_stats_distributions""#)
        .fetch_all(db())
        .await?
        .into_iter()
        .map(|row| {
            Ok((
                (row.series, row.span),
                serde_json::from_str(&row.sorted_values)?,
            ))
        })
        .collect()
}

/// A project's counts as of `today`, and every project's as of the snapshot.
struct Page {
    today: Date,
    counted: HashMap<Series, Counted>,
    distributions: HashMap<(String, String), Vec<f64>>,
}

impl Page {
    fn value(&self, series: &Series, window: Window) -> Result<i64> {
        self.counted
            .get(series)
            .map_or(Ok(0), |counted| counted.over(window, self.today))
    }

    fn compare(&self, series: &Series, window: Window) -> Result<Comparison> {
        let domain = self
            .distributions
            .get(&(series.key(), window.key().to_string()))
            .map(Vec::as_slice)
            .unwrap_or_default();
        Ok(Comparison::against(
            self.value(series, window)? as f64,
            domain,
        ))
    }

    fn stats(self, built: String, feedback: Feedback, audience: Audience) -> Result<ProjectStats> {
        let measures = SHOWN
            .iter()
            .flat_map(|(measure, windows)| windows.iter().map(move |window| (*measure, *window)))
            .map(|(measure, window)| {
                Ok(MeasureStats {
                    measure,
                    window,
                    comparison: self.compare(&Series::Measure(measure), window)?,
                })
            })
            .collect::<Result<_>>()?;

        // Every platform anything has been shared to, so that a project
        // shared to none of them still shows each with nothing.
        let mut platforms: Vec<String> = self
            .distributions
            .keys()
            .map(|(series, _)| series.as_str())
            .filter_map(|series| series.strip_prefix(Series::SHARE_PREFIX))
            .map(str::to_string)
            .chain(self.counted.keys().filter_map(|series| match series {
                Series::Share(platform) => Some(platform.clone()),
                Series::Measure(_) => None,
            }))
            .collect();
        platforms.sort_unstable();
        platforms.dedup();

        let shares = SHARE_WINDOWS
            .into_iter()
            .map(|window| {
                let platforms: Vec<(String, Comparison)> = platforms
                    .iter()
                    .map(|platform| {
                        let series = Series::Share(platform.clone());
                        Ok((platform.clone(), self.compare(&series, window)?))
                    })
                    .collect::<Result<_>>()?;

                Ok(ShareStats {
                    window,
                    total: platforms
                        .iter()
                        .map(|(_, comparison)| comparison.value as i64)
                        .sum(),
                    platforms,
                })
            })
            .collect::<Result<_>>()?;

        Ok(ProjectStats {
            today: self.today.to_string(),
            snapshot_built: built,
            measures,
            days: self.days()?,
            shares,
            audience,
            feedback,
        })
    }

    /// The project's counts for each of the last [`DAYS_KEPT`] days ending
    /// today, oldest first, days with nothing to count included.
    fn days(&self) -> Result<Vec<DayCounts>> {
        let on = |measure: Measure, day: &str| {
            self.counted
                .get(&Series::Measure(measure))
                .map_or(0, |counted| counted.on(day))
        };

        let mut days = Vec::with_capacity(DAYS_KEPT as usize);
        let mut day = snapshot::first_day(self.today, DAYS_KEPT)?;
        while day <= self.today {
            let key = day.to_string();
            days.push(DayCounts {
                views: on(Measure::Views, &key),
                visits: on(Measure::Visits, &key),
                saves: on(Measure::Saves, &key),
                contributions: on(Measure::Contributions, &key),
                day: key,
            });
            day = day.checked_add(1.day())?;
        }

        Ok(days)
    }
}

/// What each participant has contributed to a project since the
/// snapshot's last day, and when they last did: what the snapshot's figures
/// are added to, for them to be as of now.
type ContributedSince = HashMap<Ulid, (i64, String)>;

/// What each participant has contributed to `project_id` since the
/// snapshot's last day; nothing before there is a snapshot.
async fn contributed_since(project_id: Ulid) -> Result<ContributedSince> {
    match snapshot_through().await? {
        Some((_, through)) => {
            live::contributions_since(&context()?, project_id, through, today()).await
        }
        None => Ok(HashMap::new()),
    }
}

/// `found`, a participant's contributions as of the snapshot, with what
/// they have contributed since added.
fn with_since(
    user_id: Ulid,
    found: Option<(i64, String)>,
    since: Option<&(i64, String)>,
) -> Option<ParticipantContributions> {
    let (contributions, last) = match (found, since) {
        (None, None) => return None,
        (Some(found), None) => found,
        (None, Some(since)) => since.clone(),
        (Some((before, last)), Some((after, latest))) => (before + after, last.max(latest.clone())),
    };
    Some(ParticipantContributions {
        user_id,
        contributions,
        last,
    })
}

/// `log.project_participants`: what each of the asked-about participants
/// has contributed to the project, as of now.
pub async fn handle_project_participants(
    req: &async_nats::service::Request,
) -> Result<Vec<ParticipantContributions>> {
    let request: ContributionsRequest = decode_structured_message(req.message.clone())?;
    let since = contributed_since(request.project_id).await?;
    let project_id = request.project_id.to_string();
    let mut found = Vec::with_capacity(request.user_ids.len());

    for user_id in request.user_ids {
        let user = user_id.to_string();
        let row = sqlx::query!(
            r#"SELECT "contributions", "last_contribution" FROM "project_stats_participants"
               WHERE "project_id" = ? AND "user_id" = ?"#,
            project_id,
            user,
        )
        .fetch_optional(db())
        .await?;

        found.extend(with_since(
            user_id,
            row.map(|row| (row.contributions, row.last_contribution)),
            since.get(&user_id),
        ));
    }

    Ok(found)
}

/// The most contributors a page of `log.project_contributors` holds.
const MOST_CONTRIBUTORS: u32 = 5000;

/// `log.user_clickthroughs`: the projects an account has clicked through
/// to, and when it first did, by the rule [`snapshot`] counts visits by.
pub async fn handle_user_clickthroughs(
    req: &async_nats::service::Request,
) -> Result<ClickedThrough> {
    let user_id: Ulid = decode_structured_message(req.message.clone())?;
    let native = snapshot::native_since().await?;
    clickthroughs_of(&context()?, user_id, native.as_deref()).await
}

async fn clickthroughs_of(
    ctx: &SessionContext,
    user_id: Ulid,
    native: Option<&str>,
) -> Result<ClickedThrough> {
    const CLICKS_REALTIME: &str = log_service::database::tables::ClickthroughRow::CLICKS_REALTIME;

    let clicks = snapshot::visit_clicks(native);
    let from_pages = first_clicks(
        ctx,
        &format!(
            r#"SELECT "from_path", MIN("when") FROM {CLICKS_REALTIME}
               WHERE "user_id" = '{user_id}' AND {clicks}
               GROUP BY "from_path""#
        ),
    )
    .await?;

    let from_exchanges = match snapshot::exchange_visits(native) {
        Some(exchange) => {
            first_clicks(
                ctx,
                &format!(
                    r#"SELECT "page_id", MIN("when") FROM exchange_events_realtime
                       WHERE "user_id" = '{user_id}' AND {exchange}
                       GROUP BY "page_id""#
                ),
            )
            .await?
        }
        None => Vec::new(),
    };

    Ok(ClickedThrough {
        from_pages,
        from_exchanges,
    })
}

/// The rows of `sql`, which selects a place and a time.
async fn first_clicks(ctx: &SessionContext, sql: &str) -> Result<Vec<FirstClick>> {
    let mut clicks = Vec::new();
    for batch in snapshot::query(ctx, sql).await? {
        let (places, whens) = (snapshot::strings(&batch, 0)?, snapshot::strings(&batch, 1)?);
        for row in 0..batch.num_rows() {
            if !places.is_null(row) && !whens.is_null(row) {
                clicks.push(FirstClick {
                    at: places.value(row).to_string(),
                    when: whens.value(row).to_string(),
                });
            }
        }
    }
    Ok(clicks)
}

/// `log.project_contributors`: a page of everyone who has contributed to
/// the project, as of now, by user.
pub async fn handle_project_contributors(
    req: &async_nats::service::Request,
) -> Result<Vec<ParticipantContributions>> {
    let request: ContributorsRequest = decode_structured_message(req.message.clone())?;
    let since = contributed_since(request.project_id).await?;
    contributors(db(), request, &since).await
}

/// A page of the project's contributors as of the snapshot, with those who
/// have contributed since put in their places.
async fn contributors(
    pool: &sqlx::SqlitePool,
    request: ContributorsRequest,
    since: &ContributedSince,
) -> Result<Vec<ParticipantContributions>> {
    let limit = request.limit.min(MOST_CONTRIBUTORS);
    let kept = kept_contributors(pool, &request, limit).await?;

    // Those who contributed since and come before the snapshot's last on
    // this page, or after it once the snapshot's have all been paged
    // through, belong on this page; the rest come on later ones.
    let ended = kept.len() < limit as usize;
    let last_kept = kept.last().map(|(user, _)| *user);
    let mut page: BTreeMap<Ulid, Option<(i64, String)>> = kept
        .into_iter()
        .map(|(user, found)| (user, Some(found)))
        .collect();
    for user in since.keys() {
        let after = request.after.is_none_or(|after| *user > after);
        let here = ended || last_kept.is_some_and(|last| *user < last);
        if after && here {
            page.entry(*user).or_insert(None);
        }
    }

    Ok(page
        .into_iter()
        .filter_map(|(user, found)| with_since(user, found, since.get(&user)))
        .take(limit as usize)
        .collect())
}

/// A page of the project's contributors as of the snapshot.
async fn kept_contributors(
    pool: &sqlx::SqlitePool,
    request: &ContributorsRequest,
    limit: u32,
) -> Result<Vec<(Ulid, (i64, String))>> {
    let project_id = request.project_id.to_string();
    let after = request.after.map(|after| after.to_string());

    let rows = sqlx::query!(
        r#"SELECT "user_id" AS "user_id!: String", "contributions", "last_contribution"
           FROM "project_stats_participants"
           WHERE "project_id" = ?1 AND (?2 IS NULL OR "user_id" > ?2)
           ORDER BY "user_id"
           LIMIT ?3"#,
        project_id,
        after,
        limit,
    )
    .fetch_all(pool)
    .await?;

    Ok(rows
        .into_iter()
        .filter_map(|row| {
            Some((
                row.user_id.parse().ok()?,
                (row.contributions, row.last_contribution),
            ))
        })
        .collect())
}

/// Who views the project, and what else they view, counted as people, of
/// the ages they are `today`.
async fn audience(project_id: &str, today: Date) -> Result<Audience> {
    let on = today.to_string();

    let viewers = sqlx::query!(
        r#"SELECT p."gender" AS "gender?", p."birthday"
           FROM "project_stats_viewers" v
           LEFT JOIN "project_stats_people" p ON p."user_id" = v."user_id"
           WHERE v."project_id" = ?"#,
        project_id,
    )
    .fetch_all(db())
    .await?;

    let mut by_gender: HashMap<Gender, i64> = HashMap::new();
    let mut by_age: HashMap<AgeGroup, i64> = HashMap::new();
    let mut members = 0;

    for viewer in viewers {
        let gender = viewer
            .gender
            .as_deref()
            .map(Gender::from_key)
            .unwrap_or(Gender::Unknown);
        let age = AgeGroup::of(viewer.birthday.as_deref(), &on);

        members += 1;
        *by_gender.entry(gender).or_default() += 1;
        *by_age.entry(age).or_default() += 1;
    }

    let also_viewed = sqlx::query!(
        r#"SELECT o."project_id", COUNT(*) AS "members!: i64"
           FROM "project_stats_viewers" v
           JOIN "project_stats_viewers" o
             ON o."user_id" = v."user_id" AND o."project_id" <> v."project_id"
           JOIN "project_stats_projects" p
             ON p."project_id" = o."project_id" AND p."published"
           WHERE v."project_id" = ?
           GROUP BY o."project_id"
           ORDER BY 2 DESC, o."project_id"
           LIMIT ?"#,
        project_id,
        ALSO_VIEWED,
    )
    .fetch_all(db())
    .await?
    .into_iter()
    .filter_map(|row| Some((row.project_id.parse::<Ulid>().ok()?, row.members)))
    .collect();

    Ok(Audience {
        members,
        by_gender: Gender::ALL
            .into_iter()
            .map(|gender| (gender, by_gender.get(&gender).copied().unwrap_or(0)))
            .collect(),
        by_age: AgeGroup::ALL
            .into_iter()
            .map(|age| (age, by_age.get(&age).copied().unwrap_or(0)))
            .collect(),
        also_viewed,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use assert2::check;

    #[test]
    fn the_next_build_is_at_two_utc() {
        let before: Timestamp = "2026-11-17T01:00:00Z".parse().unwrap();
        let after: Timestamp = "2026-11-17T03:00:00Z".parse().unwrap();

        check!(until_next_build(before) == Duration::from_secs(60 * 60));
        check!(until_next_build(after) == Duration::from_secs(23 * 60 * 60));
    }

    #[test]
    fn the_windows_end_today_and_slide_past_the_snapshots_last_day() {
        let bees: Ulid = "01HQ3Z8Y6V2N4J5K7M8P9R0P01".parse().unwrap();
        let today = Date::constant(2026, 11, 17);
        let views = Series::Measure(Measure::Views);
        let facebook = Series::Share(String::from("facebook"));

        // The snapshot counts through yesterday, the 16th.
        let mut counted: HashMap<Series, Counted> = HashMap::new();
        let kept = counted.entry(views.clone()).or_default();
        kept.all_time = 100;
        kept.add("2026-11-10", 4);
        kept.add("2026-11-16", 2);
        let shared = counted.entry(facebook.clone()).or_default();
        shared.all_time = 1;
        shared.add("2026-10-18", 1);

        // Today so far.
        let project = ProjectSlugs {
            project_id: bees,
            published: true,
            slugs: Vec::new(),
        };
        let mut since = Tallies::new(today, vec![project]).unwrap();
        since.count(views.clone(), bees, "2026-11-17T08:00:00Z", 3);
        since.count(facebook.clone(), bees, "2026-11-17T09:00:00Z", 2);
        add_since(&mut counted, &since);

        let views = &counted[&views];
        check!(views.all_time == 103);
        // The 10th is no longer one of the last 7 days; today is.
        check!(views.over(Window::Last7, today).unwrap() == 5);
        check!(views.over(Window::Last30, today).unwrap() == 9);

        // The 18th of October is no longer one of the last 30 days.
        let shared = &counted[&facebook];
        check!(shared.all_time == 3);
        check!(shared.over(Window::Last30, today).unwrap() == 2);

        let page = Page {
            today,
            counted,
            distributions: HashMap::new(),
        };
        let days = page.days().unwrap();
        check!(days.len() == DAYS_KEPT as usize);
        check!(days.first().unwrap().day == "2026-08-20");
        check!(days.last().unwrap().day == "2026-11-17");
        check!(days.last().unwrap().views == 3);
    }

    #[tokio::test]
    async fn who_hasnt_said_counts_those_who_have_answered_since_and_new_visitors() {
        let pool = sqlx::sqlite::SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .unwrap();
        sqlx::migrate!().run(&pool).await.unwrap();

        let project = "01HQ3Z8Y6V2N4J5K7M8P9R0P01";
        let [ada, bea, cy, dee, eve]: [Ulid; 5] = [
            "01HQ3Z8Y6V2N4J5K7M8P9R0S1A",
            "01HQ3Z8Y6V2N4J5K7M8P9R0S1B",
            "01HQ3Z8Y6V2N4J5K7M8P9R0S1C",
            "01HQ3Z8Y6V2N4J5K7M8P9R0S1D",
            "01HQ3Z8Y6V2N4J5K7M8P9R0S1E",
        ]
        .map(|user| user.parse().unwrap());

        // As of the snapshot, Ada had answered, and Bea and Cy hadn't.
        for (user, answered) in [(ada, true), (bea, false), (cy, false)] {
            sqlx::query(
                "INSERT INTO project_stats_visitors VALUES (?, ?, '2026-11-01T00:00:00Z', ?)",
            )
            .bind(project)
            .bind(user.to_string())
            .bind(answered)
            .execute(&pool)
            .await
            .unwrap();
        }

        // Since, Bea has answered, and Dee and Eve have first clicked
        // through, Dee having answered.
        let figures = ProjectFigures {
            answered_since: vec![bea, dee],
            answered: vec![dee],
            ..ProjectFigures::default()
        };
        let mut since = Tallies::new(
            Date::constant(2026, 11, 17),
            vec![ProjectSlugs {
                project_id: project.parse().unwrap(),
                published: true,
                slugs: Vec::new(),
            }],
        )
        .unwrap();
        for user in [dee, eve] {
            since.visitors.insert(
                (project.parse().unwrap(), user),
                "2026-11-17T08:00:00Z".into(),
            );
        }

        // Cy and Eve.
        check!(unsaid(&pool, project, &figures, &since).await.unwrap() == 2);
    }

    #[tokio::test]
    async fn a_projects_contributors_come_in_pages_by_user() {
        let pool = sqlx::sqlite::SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .unwrap();
        sqlx::migrate!().run(&pool).await.unwrap();

        let project = "01HQ3Z8Y6V2N4J5K7M8P9R0P01";
        let users = [
            "01HQ3Z8Y6V2N4J5K7M8P9R0S1A",
            "01HQ3Z8Y6V2N4J5K7M8P9R0S1B",
            "01HQ3Z8Y6V2N4J5K7M8P9R0S1C",
        ];
        for (n, user) in users.iter().enumerate() {
            sqlx::query(
                "INSERT INTO project_stats_participants VALUES (?, ?, ?, '2026-11-01T00:00:00Z')",
            )
            .bind(project)
            .bind(user)
            .bind(n as i64 + 1)
            .execute(&pool)
            .await
            .unwrap();
        }
        sqlx::query(
            "INSERT INTO project_stats_participants VALUES \
             ('01HQ3Z8Y6V2N4J5K7M8P9R0P02', ?, 9, '2026-11-01T00:00:00Z')",
        )
        .bind(users[0])
        .execute(&pool)
        .await
        .unwrap();

        let page = |after: Option<&str>| ContributorsRequest {
            project_id: project.parse().unwrap(),
            after: after.map(|after| after.parse().unwrap()),
            limit: 2,
        };
        let none = HashMap::new();
        let first = contributors(&pool, page(None), &none).await.unwrap();
        check!(first.iter().map(|c| c.contributions).collect::<Vec<_>>() == [1, 2]);

        let rest = contributors(&pool, page(Some(users[1])), &none)
            .await
            .unwrap();
        check!(rest.len() == 1);
        check!(rest[0].user_id.to_string() == users[2]);

        // Since the snapshot, the second has contributed again, and two
        // more have contributed for the first time: one before the first,
        // and one after the last.
        let today = "2026-12-10T09:00:00Z".to_string();
        let since: ContributedSince = [
            (users[1], (5, today.clone())),
            ("01HQ3Z8Y6V2N4J5K7M8P9R0S10", (7, today.clone())),
            ("01HQ3Z8Y6V2N4J5K7M8P9R0S1D", (1, today.clone())),
        ]
        .into_iter()
        .map(|(user, counts)| (user.parse().unwrap(), counts))
        .collect();

        let mut everyone = Vec::new();
        let mut after: Option<String> = None;
        loop {
            let found = contributors(&pool, page(after.as_deref()), &since)
                .await
                .unwrap();
            let Some(last) = found.last() else {
                break;
            };
            after = Some(last.user_id.to_string());
            everyone.extend(found);
        }
        let shown: Vec<(String, i64)> = everyone
            .iter()
            .map(|c| (c.user_id.to_string(), c.contributions))
            .collect();
        check!(
            shown
                == [
                    ("01HQ3Z8Y6V2N4J5K7M8P9R0S10".to_string(), 7),
                    (users[0].to_string(), 1),
                    (users[1].to_string(), 7),
                    (users[2].to_string(), 3),
                    ("01HQ3Z8Y6V2N4J5K7M8P9R0S1D".to_string(), 1),
                ]
        );
        check!(everyone[2].last == today);
    }
}
