//! Building the daily snapshot of every project's stats, and counting what
//! has been logged about one project since it ([`Scope`]).
//!
//! Every source is read once, in full, and tallied per project and day; the
//! totals, the last 90 days, the distributions every project is compared
//! with, who clicked through to which project's site, and who viewed what
//! are then written over the previous snapshot in one transaction, so a
//! reader sees one snapshot or the other.
//!
//! A request for a project's stats counts what has been logged about it
//! since the snapshot's last day with the same functions, given a narrower
//! [`Scope`], so that the rows the two count are counted by one rule.
//!
//! Where the counts come from:
//!
//! - Views: orrery's daily view counts (`orrery_project_views`) and, from
//!   cutover on, the page views logged here, matched to a project by the slug
//!   in their path.
//! - Visits: the people who clicked through to a project's site, each dated
//!   by their first click, as orrery counts them: orrery's visits, which the
//!   join sync logged as `join` clickthroughs, and, from cutover on, clicks on
//!   a project page's Visit button and Visit clicks on an exchange's pages,
//!   by accounts signed in.
//! - Saves and joins: the user service, which holds them, and the answers of
//!   those who said they didn't join. A project's own saves and joins are
//!   read from it as they stand when its stats are asked for, so the
//!   snapshot keeps them only for what every project is compared with.
//! - Shares: orrery's share clicks (`orrery_shares`) and, from cutover on,
//!   the share log.
//! - Contributions: the participation log, one row per repetition, leaving
//!   out rows that report a join.
//!
//! What hydra logged before cutover is testing, so the views, visits and
//! shares it logged itself only count from the moment it became the primary
//! site, which the user service records.

use std::collections::{BTreeMap, HashMap, HashSet};

use anyhow::{Context, Result};
use common::{
    message::project_stats::{
        DayCounts, Decline, Gender, JoinPair, Measure, ORRERY_VISIT_LINK_TYPE, PageRequest, Person,
        ProjectSlugs, Save, VISIT_LINK_TYPE, Window, page_slug,
    },
    service::request,
    shared::db,
    timestring::TimeString,
    transaction::Immediate,
};
use datafusion::arrow::{
    array::{Array, Int64Array, StringArray},
    compute::cast,
    datatypes::DataType,
    record_batch::RecordBatch,
};
use datafusion::prelude::SessionContext;
use futures::TryStreamExt;
use jiff::{Timestamp, ToSpan, civil::Date, tz::TimeZone};
use log_service::database::tables::{ClickthroughRow, ParticipationRow};
use ulid::Ulid;

/// Rows asked for per page of a feed from another service. The service
/// may send fewer, as many as fit in one NATS message, so a short page
/// doesn't mean the feed has ended: only an empty one does.
const PAGE: u32 = 5_000;

/// How many days the snapshot keeps day by day.
pub const DAYS_KEPT: i64 = 90;

/// Rows written per INSERT statement.
const BATCH: usize = 500;

/// The spans a total is kept over.
pub const WINDOWS: [Window; 3] = [Window::AllTime, Window::Last30, Window::Last7];

/// A series of counts: one of the measures, or shares to one platform.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Series {
    Measure(Measure),
    Share(String),
}

impl Series {
    pub const SHARE_PREFIX: &'static str = "share:";

    pub fn key(&self) -> String {
        match self {
            Series::Measure(measure) => measure.key().to_string(),
            Series::Share(platform) => format!("{}{platform}", Series::SHARE_PREFIX),
        }
    }

    /// The series kept under `key`, if it names one.
    pub fn of_key(key: &str) -> Option<Series> {
        match key.strip_prefix(Series::SHARE_PREFIX) {
            Some(platform) => Some(Series::Share(platform.to_string())),
            None => Measure::ALL
                .into_iter()
                .find(|measure| measure.key() == key)
                .map(Series::Measure),
        }
    }

    /// Whether the snapshot keeps each project's own counts of the series.
    /// Saves and joins are read as they stand from the user service, which
    /// holds them, so the snapshot counts them only for what every project
    /// is compared with.
    pub fn kept(&self) -> bool {
        !matches!(self, Series::Measure(Measure::Saves | Measure::Joins))
    }
}

/// Which logged rows a count reads: every project's, for the snapshot, or
/// one project's logged on or after a day, for what has happened since the
/// snapshot's last day.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scope {
    Everything,
    Since { project: Ulid, from: Date },
}

impl Scope {
    /// The condition a row of a log meets if it is in scope by its time:
    /// every row, or those logged from the first day on. It tests `"when"`
    /// itself, so that DataFusion can pass over the Parquet whose times all
    /// fall before it.
    fn logged(&self) -> String {
        match self {
            Scope::Everything => String::from("TRUE"),
            Scope::Since { from, .. } => format!(r#""when" >= '{from}'"#),
        }
    }

    /// The condition a row of a log meets if it is in scope by the project
    /// its `column` names by id.
    fn naming(&self, column: &str) -> String {
        match self {
            Scope::Everything => String::from("TRUE"),
            Scope::Since { project, .. } => format!(r#""{column}" = '{project}'"#),
        }
    }

    /// The project in scope, as a cache table names it; `None` for all.
    fn project(&self) -> Option<String> {
        match self {
            Scope::Everything => None,
            Scope::Since { project, .. } => Some(project.to_string()),
        }
    }

    /// The first day in scope, `YYYY-MM-DD`; empty, which sorts before
    /// every day, for all of them.
    fn from_day(&self) -> String {
        match self {
            Scope::Everything => String::new(),
            Scope::Since { from, .. } => from.to_string(),
        }
    }
}

/// The last day the snapshot built at `now` counts: the last whole UTC day.
pub fn through_for(now: Timestamp) -> Result<Date> {
    Ok(now.to_zoned(TimeZone::UTC).date().yesterday()?)
}

/// The first day of the window of `days` days ending `through`.
pub fn first_day(through: Date, days: i64) -> Result<Date> {
    Ok(through.checked_sub((days - 1).days())?)
}

/// A total over each window.
#[derive(Debug, Default, Clone, Copy, PartialEq)]
pub(super) struct Tally {
    pub(super) all_time: i64,
    last_30: i64,
    last_7: i64,
}

impl Tally {
    fn get(self, window: Window) -> i64 {
        match window {
            Window::AllTime => self.all_time,
            Window::Last30 => self.last_30,
            Window::Last7 => self.last_7,
        }
    }
}

/// Everything the snapshot holds, before it is written; or what has been
/// logged about one project since the snapshot, tallied the same way.
#[derive(Debug, Default)]
pub struct Tallies {
    through: String,
    first_7: String,
    first_30: String,
    first_kept: String,
    published: HashMap<Ulid, bool>,
    by_slug: HashMap<String, Ulid>,
    pub(super) totals: HashMap<(Series, Ulid), Tally>,
    /// Each project's views, visits and contributions on each of the last
    /// [`DAYS_KEPT`] days that had any.
    pub(super) days: BTreeMap<(Ulid, String), DayCounts>,
    /// Each project's shares to each platform on each of the last
    /// [`DAYS_KEPT`] days that had any.
    pub(super) share_days: BTreeMap<(Ulid, String, String), i64>,
    viewers: HashMap<(Ulid, Ulid), i64>,
    /// Who clicked through to which project by the last day, and when they
    /// first did.
    pub(super) visitors: HashMap<(Ulid, Ulid), String>,
    joiners: HashSet<(Ulid, Ulid)>,
    decliners: HashSet<(Ulid, Ulid)>,
    people: Vec<Person>,
    /// The accounts deleted, whom no row names.
    forgotten: HashSet<Ulid>,
    /// Each signed-in participant's contributions to each project, and when
    /// they last contributed.
    pub(super) participants: Vec<(Ulid, Ulid, i64, String)>,
}

impl Tallies {
    pub fn new(through: Date, projects: Vec<ProjectSlugs>) -> Result<Tallies> {
        let mut tallies = Tallies {
            through: through.to_string(),
            first_7: first_day(through, 7)?.to_string(),
            first_30: first_day(through, 30)?.to_string(),
            first_kept: first_day(through, DAYS_KEPT)?.to_string(),
            ..Tallies::default()
        };

        for project in projects {
            tallies
                .published
                .insert(project.project_id, project.published);
            for slug in project.slugs {
                tallies.by_slug.insert(slug, project.project_id);
            }
        }

        Ok(tallies)
    }

    /// The project a site path is the page of.
    fn project_at(&self, path: &str) -> Option<Ulid> {
        self.by_slug.get(&page_slug(path)?).copied()
    }

    /// The project an id names, if it is one.
    fn project(&self, id: &str) -> Option<Ulid> {
        id.parse().ok().filter(|id| self.published.contains_key(id))
    }

    /// Count `n` of `series` for `project` on `day` (or the day a longer
    /// timestamp starts with). Days after the snapshot's last are not
    /// counted, nor are dates that are not dates.
    pub(super) fn count(&mut self, series: Series, project: Ulid, day: &str, n: i64) {
        let Some(day) = day.get(..10) else {
            return;
        };

        if n == 0 || day > self.through.as_str() || day.as_bytes().get(4) != Some(&b'-') {
            return;
        }

        let tally = self.totals.entry((series.clone(), project)).or_default();
        tally.all_time += n;
        if day >= self.first_30.as_str() {
            tally.last_30 += n;
        }
        if day >= self.first_7.as_str() {
            tally.last_7 += n;
        }

        if day < self.first_kept.as_str() || !series.kept() {
            return;
        }

        if let Series::Share(platform) = series {
            *self
                .share_days
                .entry((project, platform, day.to_string()))
                .or_default() += n;
            return;
        }

        let counts = self
            .days
            .entry((project, day.to_string()))
            .or_insert_with(|| DayCounts {
                day: day.to_string(),
                ..DayCounts::default()
            });

        match series {
            Series::Measure(Measure::Views) => counts.views += n,
            Series::Measure(Measure::Visits) => counts.visits += n,
            Series::Measure(Measure::Contributions) => counts.contributions += n,
            Series::Measure(Measure::Saves | Measure::Joins) | Series::Share(_) => {}
        }
    }

    /// That `user` clicked through to `project` at `when`, which counts as
    /// their visit if it's their first. A click after the last day counted
    /// makes no one a visitor yet.
    fn visited(&mut self, project: Ulid, user: Ulid, when: &str) {
        if when.get(..10).is_none_or(|day| day > self.through.as_str()) {
            return;
        }

        self.visitors
            .entry((project, user))
            .and_modify(|first| {
                if when < first.as_str() {
                    *first = when.to_string();
                }
            })
            .or_insert_with(|| when.to_string());
    }

    /// Count each visitor's visit, on the day of their first click through.
    pub(super) fn count_visitors(&mut self) {
        let visits: Vec<(Ulid, String)> = self
            .visitors
            .iter()
            .map(|((project, _), first)| (*project, first.clone()))
            .collect();
        for (project, first) in visits {
            self.count(Series::Measure(Measure::Visits), project, &first, 1);
        }
    }

    /// Whether `user` has joined `project`, or said they didn't: whether
    /// they have answered, as orrery's joins record it.
    fn answered(&self, pair: &(Ulid, Ulid)) -> bool {
        self.joiners.contains(pair) || self.decliners.contains(pair)
    }

    /// What every project with any of each series has of it over each span,
    /// ascending.
    fn distributions(&self) -> BTreeMap<(String, &'static str), Vec<f64>> {
        let mut distributions: BTreeMap<(String, &'static str), Vec<f64>> = BTreeMap::new();

        for ((series, _), tally) in &self.totals {
            for window in WINDOWS {
                let total = tally.get(window);
                if total > 0 {
                    distributions
                        .entry((series.key(), window.key()))
                        .or_default()
                        .push(total as f64);
                }
            }
        }

        for values in distributions.values_mut() {
            values.sort_by(f64::total_cmp);
        }

        distributions
    }
}

/// The condition a row logged by hydra meets if it is real traffic: that it
/// was logged after hydra became the primary site. `None` until it has.
pub async fn native_since() -> Result<Option<String>> {
    let primary: Option<TimeString> = request("user.stats.primary_since", ())
        .await
        .context("asking when hydra became primary")?;
    match primary {
        Some(since) => {
            let since = Timestamp::try_from(since).context("reading the primary-since time")?;
            Ok(Some(format!(
                r#"to_timestamp("when") >= to_timestamp('{since}')"#
            )))
        }
        None => Ok(None),
    }
}

/// The condition a row of `clicks_realtime` meets if it is a click through
/// to a project's site from its page: one of orrery's visits, or, from
/// cutover on, a click on a project page's Visit button. `native` is
/// [`native_since`]'s.
pub fn visit_clicks(native: Option<&str>) -> String {
    let since = since_cutover(native);
    format!(
        r#"("link_type" = '{ORRERY_VISIT_LINK_TYPE}'
            OR ("link_type" = '{VISIT_LINK_TYPE}' AND {since}))"#
    )
}

/// The condition a row of `exchange_events_realtime` meets if it is a click
/// through to a project's site from an exchange's page, logged by hydra from
/// cutover on; `None` before. Orrery's own exchange visits are already among
/// its visits; the ones synced into the exchange log are told apart by their
/// ids, which carry no time.
pub fn exchange_visits(native: Option<&str>) -> Option<String> {
    native.map(|since| {
        format!(
            r#""action" = 'visit' AND "page_id" IS NOT NULL
               AND "event_id" NOT LIKE '0000000000%' AND {since}"#
        )
    })
}

/// Build the snapshot as of `now` and write it.
pub async fn build(ctx: &SessionContext, now: Timestamp) -> Result<()> {
    let through = through_for(now)?;
    let projects = paged::<Ulid, ProjectSlugs>("frontend.entity.project_slugs", |project| {
        project.project_id
    })
    .await
    .context("reading the projects' slugs")?;

    let mut tallies = Tallies::new(through, projects)?;

    let native = native_since().await?;
    let native = native.as_deref();
    let scope = Scope::Everything;

    count_views(ctx, &mut tallies, native, scope).await?;
    count_viewers(ctx, &mut tallies, native).await?;
    gather_visits(ctx, &mut tallies, native, scope).await?;
    tallies.count_visitors();
    count_shares(ctx, &mut tallies, native, scope).await?;
    count_contributions(ctx, &mut tallies, scope).await?;
    gather_participants(ctx, &mut tallies, scope).await?;
    count_saves(&mut tallies).await?;
    count_joins(&mut tallies).await?;
    count_declines(&mut tallies).await?;

    tallies.people = paged::<Ulid, Person>("user.stats.people", |person| person.user_id)
        .await
        .context("reading who viewers are")?;
    tallies.forgotten = crate::forgotten::forgotten()
        .await
        .context("reading the accounts deleted")?;

    write(&tallies, now).await
}

/// Every row of one of another service's paged feeds, `key` naming the
/// cursor each row leaves.
async fn paged<K, T>(subject: &'static str, key: impl Fn(&T) -> K) -> Result<Vec<T>>
where
    K: serde::Serialize + Clone,
    T: serde::de::DeserializeOwned,
{
    every_page(|page| async move { request(subject, &page).await }, key).await
}

/// Every row of a paged feed, each page fetched by `fetch`.
async fn every_page<K, T, Page>(
    mut fetch: impl FnMut(PageRequest<K>) -> Page,
    key: impl Fn(&T) -> K,
) -> Result<Vec<T>>
where
    K: Clone,
    Page: Future<Output = Result<Vec<T>>>,
{
    let mut rows = Vec::new();
    let mut page = PageRequest::<K>::first(PAGE);

    loop {
        let batch = fetch(page.clone()).await?;
        let Some(last) = batch.last() else {
            return Ok(rows);
        };

        page.after = Some(key(last));
        rows.extend(batch);
    }
}

pub(super) async fn query(ctx: &SessionContext, sql: &str) -> Result<Vec<RecordBatch>> {
    let frame = ctx
        .sql(sql)
        .await
        .with_context(|| format!("planning {sql}"))?;
    Ok(frame.collect().await?)
}

/// A column of a result as strings, whatever string type it came as.
pub(super) fn strings(batch: &RecordBatch, column: usize) -> Result<StringArray> {
    let array = cast(batch.column(column), &DataType::Utf8)?;
    Ok(array
        .as_any()
        .downcast_ref::<StringArray>()
        .context("a string column")?
        .clone())
}

/// A column of a result as 64-bit integers.
fn integers(batch: &RecordBatch, column: usize) -> Result<Int64Array> {
    let array = cast(batch.column(column), &DataType::Int64)?;
    Ok(array
        .as_any()
        .downcast_ref::<Int64Array>()
        .context("an integer column")?
        .clone())
}

/// A clause keeping rows logged from cutover on, or keeping none before it.
fn since_cutover(native: Option<&str>) -> &str {
    native.unwrap_or("FALSE")
}

/// One project's views on one day, as orrery counted them.
struct DayViews {
    project_id: String,
    day: String,
    views: i64,
}

/// Count the views of each project's page in `scope`.
pub(super) async fn count_views(
    ctx: &SessionContext,
    tallies: &mut Tallies,
    native: Option<&str>,
    scope: Scope,
) -> Result<()> {
    // Two statements rather than one with an optional project, so that one
    // project's days are a seek on the table's key.
    let mut legacy = match scope {
        Scope::Everything => sqlx::query_as!(
            DayViews,
            r#"SELECT "project_id", "day", "views" FROM "orrery_project_views""#
        )
        .fetch(db()),
        Scope::Since { project, from } => {
            let (project, from) = (project.to_string(), from.to_string());
            sqlx::query_as!(
                DayViews,
                r#"SELECT "project_id", "day", "views" FROM "orrery_project_views"
                   WHERE "project_id" = ? AND "day" >= ?"#,
                project,
                from,
            )
            .fetch(db())
        }
    };

    while let Some(row) = legacy.try_next().await? {
        if let Some(project) = tallies.project(&row.project_id) {
            tallies.count(
                Series::Measure(Measure::Views),
                project,
                &row.day,
                row.views,
            );
        }
    }

    let Some(native) = native else {
        return Ok(());
    };

    let logged = scope.logged();
    let by_day = query(
        ctx,
        &format!(
            r#"SELECT "path", substr("when", 1, 10), COUNT(*)
               FROM page_views_realtime
               WHERE {native} AND {logged}
               GROUP BY "path", substr("when", 1, 10)"#
        ),
    )
    .await?;

    for batch in &by_day {
        let (paths, days, counts) = (strings(batch, 0)?, strings(batch, 1)?, integers(batch, 2)?);
        for row in 0..batch.num_rows() {
            if let Some(project) = tallies.project_at(paths.value(row)) {
                tallies.count(
                    Series::Measure(Measure::Views),
                    project,
                    days.value(row),
                    counts.value(row),
                );
            }
        }
    }

    Ok(())
}

/// Count how many times each signed-in account viewed each project's page,
/// for the audience.
async fn count_viewers(
    ctx: &SessionContext,
    tallies: &mut Tallies,
    native: Option<&str>,
) -> Result<()> {
    let Some(native) = native else {
        return Ok(());
    };

    let by_viewer = query(
        ctx,
        &format!(
            r#"SELECT "path", "user_id", COUNT(*)
               FROM page_views_realtime
               WHERE "user_id" IS NOT NULL AND {native}
               GROUP BY "path", "user_id""#
        ),
    )
    .await?;

    for batch in &by_viewer {
        let (paths, users, counts) = (strings(batch, 0)?, strings(batch, 1)?, integers(batch, 2)?);
        for row in 0..batch.num_rows() {
            let Some(project) = tallies.project_at(paths.value(row)) else {
                continue;
            };
            let Ok(user) = users.value(row).parse::<Ulid>() else {
                continue;
            };
            *tallies.viewers.entry((project, user)).or_default() += counts.value(row);
        }
    }

    Ok(())
}

/// Gather who clicked through to each project's site in `scope`, and when
/// each first did; [`Tallies::count_visitors`] then counts them.
pub(super) async fn gather_visits(
    ctx: &SessionContext,
    tallies: &mut Tallies,
    native: Option<&str>,
    scope: Scope,
) -> Result<()> {
    const CLICKS_REALTIME: &str = ClickthroughRow::CLICKS_REALTIME;

    let clicks = visit_clicks(native);
    let logged = scope.logged();

    let visitors = query(
        ctx,
        &format!(
            r#"SELECT "from_path", "user_id", MIN("when")
               FROM {CLICKS_REALTIME}
               WHERE "user_id" IS NOT NULL AND {clicks} AND {logged}
               GROUP BY "from_path", "user_id""#
        ),
    )
    .await?;

    for batch in &visitors {
        let (paths, users, firsts) = (strings(batch, 0)?, strings(batch, 1)?, strings(batch, 2)?);
        for row in 0..batch.num_rows() {
            if let (Some(project), Ok(user)) = (
                tallies.project_at(paths.value(row)),
                users.value(row).parse::<Ulid>(),
            ) {
                tallies.visited(project, user, firsts.value(row));
            }
        }
    }

    if let Some(exchange) = exchange_visits(native) {
        let naming = scope.naming("page_id");
        let visitors = query(
            ctx,
            &format!(
                r#"SELECT "page_id", "user_id", MIN("when")
                   FROM exchange_events_realtime
                   WHERE "user_id" IS NOT NULL AND {exchange} AND {logged} AND {naming}
                   GROUP BY "page_id", "user_id""#
            ),
        )
        .await?;

        for batch in &visitors {
            let (pages, users, firsts) =
                (strings(batch, 0)?, strings(batch, 1)?, strings(batch, 2)?);
            for row in 0..batch.num_rows() {
                if let (Some(project), Ok(user)) = (
                    tallies.project(pages.value(row)),
                    users.value(row).parse::<Ulid>(),
                ) {
                    tallies.visited(project, user, firsts.value(row));
                }
            }
        }
    }

    Ok(())
}

/// Count the shares of each project in `scope`, by platform.
pub(super) async fn count_shares(
    ctx: &SessionContext,
    tallies: &mut Tallies,
    native: Option<&str>,
    scope: Scope,
) -> Result<()> {
    let (project, from) = (scope.project(), scope.from_day());
    let legacy = sqlx::query!(
        r#"SELECT "entity_id", "platform", substr("when", 1, 10) AS "day!: String",
                  COUNT(*) AS "count!: i64"
           FROM "orrery_shares"
           WHERE (?1 IS NULL OR "entity_id" = ?1) AND "when" >= ?2
           GROUP BY "entity_id", "platform", substr("when", 1, 10)"#,
        project,
        from,
    )
    .fetch_all(db())
    .await?;

    for row in legacy {
        if let Some(project) = tallies.project(&row.entity_id) {
            let platform = row.platform.to_lowercase();
            tallies.count(Series::Share(platform), project, &row.day, row.count);
        }
    }

    let Some(native) = native else {
        return Ok(());
    };

    let (logged, naming) = (scope.logged(), scope.naming("target_id"));
    let by_day = query(
        ctx,
        &format!(
            r#"SELECT "target_id", "platform", substr("when", 1, 10), COUNT(*)
               FROM share_events_realtime
               WHERE {native} AND {logged} AND {naming}
               GROUP BY "target_id", "platform", substr("when", 1, 10)"#
        ),
    )
    .await?;

    for batch in &by_day {
        let (targets, platforms, days, counts) = (
            strings(batch, 0)?,
            strings(batch, 1)?,
            strings(batch, 2)?,
            integers(batch, 3)?,
        );
        for row in 0..batch.num_rows() {
            if let Some(project) = tallies.project(targets.value(row)) {
                tallies.count(
                    Series::Share(platforms.value(row).to_lowercase()),
                    project,
                    days.value(row),
                    counts.value(row),
                );
            }
        }
    }

    Ok(())
}

/// The condition a row of `participation_realtime` meets if it reports a
/// contribution in `scope`, rather than a join.
fn contribution_rows(scope: Scope) -> String {
    let joins = ParticipationRow::JOIN_TASK_NAMES
        .map(|task| format!("'{}'", task.replace('\'', "''")))
        .join(", ");
    let (logged, naming) = (scope.logged(), scope.naming("entity_id"));
    format!(r#"("task_name" IS NULL OR "task_name" NOT IN ({joins})) AND {logged} AND {naming}"#)
}

/// Count the contributions to each project in `scope`, by day.
pub(super) async fn count_contributions(
    ctx: &SessionContext,
    tallies: &mut Tallies,
    scope: Scope,
) -> Result<()> {
    let contributions = contribution_rows(scope);

    let by_day = query(
        ctx,
        &format!(
            r#"SELECT "entity_id", substr("when", 1, 10), COUNT(*)
               FROM participation_realtime
               WHERE {contributions}
               GROUP BY "entity_id", substr("when", 1, 10)"#
        ),
    )
    .await?;

    for batch in &by_day {
        let (entities, days, counts) =
            (strings(batch, 0)?, strings(batch, 1)?, integers(batch, 2)?);
        for row in 0..batch.num_rows() {
            if let Some(project) = tallies.project(entities.value(row)) {
                tallies.count(
                    Series::Measure(Measure::Contributions),
                    project,
                    days.value(row),
                    counts.value(row),
                );
            }
        }
    }

    Ok(())
}

/// Gather what each signed-in participant contributed to each project in
/// `scope`, through the last day counted, and when they last did.
pub(super) async fn gather_participants(
    ctx: &SessionContext,
    tallies: &mut Tallies,
    scope: Scope,
) -> Result<()> {
    let contributions = contribution_rows(scope);
    let through = &tallies.through;
    let by_participant = query(
        ctx,
        &format!(
            r#"SELECT "entity_id", "user_id", COUNT(*), MAX("when")
               FROM participation_realtime
               WHERE "user_id" IS NOT NULL AND {contributions}
                 AND substr("when", 1, 10) <= '{through}'
               GROUP BY "entity_id", "user_id""#
        ),
    )
    .await?;

    for batch in &by_participant {
        let (entities, users, counts, lasts) = (
            strings(batch, 0)?,
            strings(batch, 1)?,
            integers(batch, 2)?,
            strings(batch, 3)?,
        );
        for row in 0..batch.num_rows() {
            let Some(project) = tallies.project(entities.value(row)) else {
                continue;
            };
            let Ok(user) = users.value(row).parse::<Ulid>() else {
                continue;
            };
            tallies.participants.push((
                project,
                user,
                counts.value(row),
                lasts.value(row).to_string(),
            ));
        }
    }

    Ok(())
}

async fn count_saves(tallies: &mut Tallies) -> Result<()> {
    let saves =
        paged::<(Ulid, Ulid), Save>("user.stats.saves", |save| (save.user_id, save.project_id))
            .await
            .context("reading saves")?;

    for save in saves {
        if tallies.published.contains_key(&save.project_id) {
            tallies.count(
                Series::Measure(Measure::Saves),
                save.project_id,
                &save.day,
                1,
            );
        }
    }

    Ok(())
}

async fn count_joins(tallies: &mut Tallies) -> Result<()> {
    let joins =
        paged::<(Ulid, Ulid), JoinPair>("user.stats.joins", |join| (join.user_id, join.project_id))
            .await
            .context("reading joins")?;

    for join in joins {
        if tallies.published.contains_key(&join.project_id) {
            tallies.count(
                Series::Measure(Measure::Joins),
                join.project_id,
                &join.when,
                1,
            );
            tallies.joiners.insert((join.project_id, join.user_id));
        }
    }

    Ok(())
}

async fn count_declines(tallies: &mut Tallies) -> Result<()> {
    let declines = paged::<(Ulid, Ulid), Decline>("user.stats.declines", |decline| {
        (decline.user_id, decline.project_id)
    })
    .await
    .context("reading declines")?;

    for decline in declines {
        if tallies.published.contains_key(&decline.project_id) {
            tallies
                .decliners
                .insert((decline.project_id, decline.user_id));
        }
    }

    Ok(())
}

/// Replace the snapshot with `tallies`.
async fn write(tallies: &Tallies, now: Timestamp) -> Result<()> {
    let rows = Rows::of(tallies)?;

    let mut tx = Immediate::begin_with_retry(db(), None, None).await?;

    for clear in [
        r#"DELETE FROM "project_stats_projects""#,
        r#"DELETE FROM "project_stats_totals""#,
        r#"DELETE FROM "project_stats_days""#,
        r#"DELETE FROM "project_stats_share_days""#,
        r#"DELETE FROM "project_stats_distributions""#,
        r#"DELETE FROM "project_stats_visitors""#,
        r#"DELETE FROM "project_stats_viewers""#,
        r#"DELETE FROM "project_stats_people""#,
        r#"DELETE FROM "project_stats_participants""#,
    ] {
        sqlx::query(clear).execute(&mut tx).await?;
    }

    insert(
        &mut tx,
        r#"INSERT INTO "project_stats_projects" ("project_id", "published") "#,
        rows.projects,
        |mut row, (project, published)| {
            row.push_bind(project).push_bind(published);
        },
    )
    .await?;

    insert(
        &mut tx,
        r#"INSERT INTO "project_stats_totals" ("project_id", "series", "span", "total") "#,
        rows.totals,
        |mut row, (project, series, span, total)| {
            row.push_bind(project)
                .push_bind(series)
                .push_bind(span)
                .push_bind(total);
        },
    )
    .await?;

    insert(
        &mut tx,
        r#"INSERT INTO "project_stats_days"
           ("project_id", "day", "views", "visits", "contributions") "#,
        rows.days,
        |mut row, (project, counts)| {
            row.push_bind(project)
                .push_bind(counts.day)
                .push_bind(counts.views)
                .push_bind(counts.visits)
                .push_bind(counts.contributions);
        },
    )
    .await?;

    insert(
        &mut tx,
        r#"INSERT INTO "project_stats_share_days" ("project_id", "platform", "day", "shares") "#,
        rows.share_days,
        |mut row, (project, platform, day, shares)| {
            row.push_bind(project)
                .push_bind(platform)
                .push_bind(day)
                .push_bind(shares);
        },
    )
    .await?;

    insert(
        &mut tx,
        r#"INSERT INTO "project_stats_distributions" ("series", "span", "sorted_values") "#,
        rows.distributions,
        |mut row, (series, span, values)| {
            row.push_bind(series).push_bind(span).push_bind(values);
        },
    )
    .await?;

    insert(
        &mut tx,
        r#"INSERT INTO "project_stats_visitors"
           ("project_id", "user_id", "first_click", "answered") "#,
        rows.visitors,
        |mut row, (project, user, first, answered)| {
            row.push_bind(project)
                .push_bind(user)
                .push_bind(first)
                .push_bind(answered);
        },
    )
    .await?;

    insert(
        &mut tx,
        r#"INSERT INTO "project_stats_viewers" ("project_id", "user_id", "views") "#,
        rows.viewers,
        |mut row, (project, user, views)| {
            row.push_bind(project).push_bind(user).push_bind(views);
        },
    )
    .await?;

    insert(
        &mut tx,
        r#"INSERT INTO "project_stats_people" ("user_id", "gender", "birthday") "#,
        rows.people,
        |mut row, (user, gender, birthday)| {
            row.push_bind(user).push_bind(gender).push_bind(birthday);
        },
    )
    .await?;

    insert(
        &mut tx,
        r#"INSERT INTO "project_stats_participants"
           ("project_id", "user_id", "contributions", "last_contribution") "#,
        rows.participants,
        |mut row, (project, user, contributions, last)| {
            row.push_bind(project)
                .push_bind(user)
                .push_bind(contributions)
                .push_bind(last);
        },
    )
    .await?;

    let built = now.to_string();
    sqlx::query!(
        r#"INSERT INTO "project_stats_snapshot" ("id", "built", "through")
           VALUES (1, ?, ?)
           ON CONFLICT ("id") DO UPDATE SET "built" = excluded."built",
                                            "through" = excluded."through""#,
        built,
        tallies.through,
    )
    .execute(&mut tx)
    .await?;

    tx.commit().await?;

    Ok(())
}

/// The rows of each snapshot table, as they are written.
struct Rows {
    projects: Vec<(String, bool)>,
    totals: Vec<(String, String, &'static str, i64)>,
    days: Vec<(String, DayCounts)>,
    share_days: Vec<(String, String, String, i64)>,
    distributions: Vec<(String, &'static str, String)>,
    visitors: Vec<(String, String, String, bool)>,
    viewers: Vec<(String, String, i64)>,
    people: Vec<(String, &'static str, Option<String>)>,
    participants: Vec<(String, String, i64, String)>,
}

impl Rows {
    fn of(tallies: &Tallies) -> Result<Rows> {
        let staff: HashSet<Ulid> = tallies
            .people
            .iter()
            .filter(|person| person.is_staff)
            .map(|person| person.user_id)
            .collect();

        // A request works out each window ending today from the days, so
        // only all-time totals are kept.
        let totals = tallies
            .totals
            .iter()
            .filter(|((series, _), tally)| series.kept() && tally.all_time > 0)
            .map(|((series, project), tally)| {
                (
                    project.to_string(),
                    series.key(),
                    Window::AllTime.key(),
                    tally.all_time,
                )
            })
            .collect();

        let mut distributions = Vec::new();
        for ((series, span), values) in tallies.distributions() {
            distributions.push((series, span, serde_json::to_string(&values)?));
        }

        Ok(Rows {
            projects: tallies
                .published
                .iter()
                .map(|(project, published)| (project.to_string(), *published))
                .collect(),
            totals,
            days: tallies
                .days
                .iter()
                .map(|((project, _), counts)| (project.to_string(), counts.clone()))
                .collect(),
            share_days: tallies
                .share_days
                .iter()
                .map(|((project, platform, day), shares)| {
                    (project.to_string(), platform.clone(), day.clone(), *shares)
                })
                .collect(),
            distributions,
            visitors: tallies
                .visitors
                .iter()
                .filter(|((_, user), _)| !tallies.forgotten.contains(user))
                .map(|(pair, first)| {
                    (
                        pair.0.to_string(),
                        pair.1.to_string(),
                        first.clone(),
                        tallies.answered(pair),
                    )
                })
                .collect(),
            viewers: tallies
                .viewers
                .iter()
                .filter(|((_, user), _)| !staff.contains(user) && !tallies.forgotten.contains(user))
                .map(|((project, user), views)| (project.to_string(), user.to_string(), *views))
                .collect(),
            people: tallies
                .people
                .iter()
                .filter(|person| !person.is_staff)
                .filter(|person| person.gender != Gender::Unknown || person.birthday.is_some())
                .map(|person| {
                    (
                        person.user_id.to_string(),
                        person.gender.key(),
                        person.birthday.clone(),
                    )
                })
                .collect(),
            participants: tallies
                .participants
                .iter()
                .filter(|(_, user, _, _)| !tallies.forgotten.contains(user))
                .map(|(project, user, contributions, last)| {
                    (
                        project.to_string(),
                        user.to_string(),
                        *contributions,
                        last.clone(),
                    )
                })
                .collect(),
        })
    }
}

/// Insert `rows` with `head`, the INSERT up to its VALUES, in batches.
async fn insert<T>(
    tx: &mut Immediate,
    head: &'static str,
    rows: Vec<T>,
    bind: impl Fn(sqlx::query_builder::Separated<'_, sqlx::Sqlite, &'static str>, T),
) -> Result<()> {
    let mut rows = rows.into_iter().peekable();

    while rows.peek().is_some() {
        let mut builder = sqlx::QueryBuilder::<sqlx::Sqlite>::new(head);
        builder.push_values(rows.by_ref().take(BATCH), &bind);
        builder.build().execute(&mut *tx).await?;
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use assert2::check;

    const BEES: &str = "01HQ3Z8Y6V2N4J5K7M8P9R0P01";
    const MOTHS: &str = "01HQ3Z8Y6V2N4J5K7M8P9R0P02";
    const ADA: &str = "01HQ3Z8Y6V2N4J5K7M8P9R0S1A";
    const BEA: &str = "01HQ3Z8Y6V2N4J5K7M8P9R0S1B";

    #[tokio::test]
    async fn a_feed_is_read_to_its_end_whatever_the_pages_hold() {
        // A service that sends fewer rows than asked for, as the frontend's
        // project slugs do, a page at a time.
        let feed: Vec<u32> = (1..=2_500).collect();
        let mut asked = 0;
        let rows = every_page(
            |page: PageRequest<u32>| {
                asked += 1;
                let rows: Vec<u32> = feed
                    .iter()
                    .copied()
                    .filter(|row| page.after.is_none_or(|after| *row > after))
                    .take(page.limit.min(1_000) as usize)
                    .collect();
                async move { Ok(rows) }
            },
            |row| *row,
        )
        .await
        .unwrap();

        check!(rows == feed);
        check!(asked == 4);
    }

    fn tallies() -> Tallies {
        let project = |id: &str, slug: &str| ProjectSlugs {
            project_id: id.parse().unwrap(),
            published: true,
            slugs: vec![slug.to_string()],
        };

        Tallies::new(
            Date::constant(2026, 11, 16),
            vec![project(BEES, "bee-count"), project(MOTHS, "moth-night")],
        )
        .unwrap()
    }

    #[test]
    fn a_count_lands_in_each_window_it_falls_in() {
        let mut tallies = tallies();
        let bees: Ulid = BEES.parse().unwrap();
        let views = Series::Measure(Measure::Views);

        tallies.count(views.clone(), bees, "2026-11-16T23:00:00Z", 1);
        tallies.count(views.clone(), bees, "2026-11-01", 10);
        tallies.count(views.clone(), bees, "2025-01-01", 100);
        tallies.count(views.clone(), bees, "2026-11-17", 1_000);

        check!(
            tallies.totals[&(views, bees)]
                == Tally {
                    all_time: 111,
                    last_30: 11,
                    last_7: 1,
                }
        );
        check!(tallies.days.len() == 2);
    }

    #[test]
    fn a_path_finds_its_project_by_any_slug() {
        let tallies = tallies();

        check!(tallies.project_at("/projects/bee-count") == Some(BEES.parse().unwrap()));
        check!(tallies.project_at("/Moth-Night") == Some(MOTHS.parse().unwrap()));
        check!(tallies.project_at("/projects/bee-count/stats") == None);
        check!(tallies.project_at("/about") == None);
    }

    #[test]
    fn each_visitor_is_kept_with_whether_they_have_answered() {
        let mut tallies = tallies();
        let bees: Ulid = BEES.parse().unwrap();
        let (ada, bea): (Ulid, Ulid) = (ADA.parse().unwrap(), BEA.parse().unwrap());
        let cy: Ulid = "01HQ3Z8Y6V2N4J5K7M8P9R0S1C".parse().unwrap();

        // Ada joined and Bea said she didn't; Cy clicked through and hasn't
        // said.
        tallies.joiners.insert((bees, ada));
        tallies.decliners.insert((bees, bea));
        for user in [ada, bea, cy] {
            tallies.visited(bees, user, "2026-11-01T00:00:00Z");
        }

        let mut visitors = Rows::of(&tallies).unwrap().visitors;
        visitors.sort();
        let answered: Vec<(&str, bool)> = visitors
            .iter()
            .map(|(_, user, _, answered)| (user.as_str(), *answered))
            .collect();
        check!(answered == [(ADA, true), (BEA, true), (cy.to_string().as_str(), false)]);
    }

    #[test]
    fn a_click_after_the_last_day_makes_no_visitor_yet() {
        let mut tallies = tallies();
        let bees: Ulid = BEES.parse().unwrap();
        let (ada, bea): (Ulid, Ulid) = (ADA.parse().unwrap(), BEA.parse().unwrap());

        tallies.visited(bees, ada, "2026-11-17T00:30:00Z");
        tallies.visited(bees, bea, "2026-11-17T00:30:00Z");
        tallies.visited(bees, bea, "2026-11-16T23:30:00Z");
        tallies.count_visitors();

        check!(tallies.visitors.len() == 1);
        check!(tallies.visitors[&(bees, bea)] == "2026-11-16T23:30:00Z");
        check!(tallies.totals[&(Series::Measure(Measure::Visits), bees)].all_time == 1);
    }

    #[test]
    fn shares_are_kept_by_platform_and_day_and_saves_and_joins_by_neither() {
        let mut tallies = tallies();
        let bees: Ulid = BEES.parse().unwrap();
        let facebook = Series::Share(String::from("facebook"));

        tallies.count(facebook.clone(), bees, "2026-11-16T10:00:00Z", 2);
        tallies.count(facebook.clone(), bees, "2026-11-16", 1);
        tallies.count(
            Series::Share(String::from("linkedin")),
            bees,
            "2026-11-15",
            1,
        );
        tallies.count(facebook.clone(), bees, "2020-01-01", 5);
        tallies.count(Series::Measure(Measure::Saves), bees, "2026-11-16", 1);
        tallies.count(Series::Measure(Measure::Joins), bees, "2026-11-16", 1);

        check!(tallies.share_days.len() == 2);
        check!(
            tallies.share_days[&(bees, String::from("facebook"), String::from("2026-11-16"))] == 3
        );
        check!(tallies.days.is_empty());

        let rows = Rows::of(&tallies).unwrap();
        let mut totals: Vec<(String, i64)> = rows
            .totals
            .iter()
            .map(|(_, series, span, total)| {
                check!(*span == "all_time");
                (series.clone(), *total)
            })
            .collect();
        totals.sort();
        check!(totals == [(facebook.key(), 8), (String::from("share:linkedin"), 1)]);
        check!(rows.share_days.len() == 2);
    }

    #[test]
    fn a_visit_is_a_person_counted_on_the_day_of_their_first_click() {
        let mut tallies = tallies();
        let bees: Ulid = BEES.parse().unwrap();
        let ada: Ulid = ADA.parse().unwrap();

        tallies.visited(bees, ada, "2026-11-10T00:00:00Z");
        tallies.visited(bees, ada, "2026-11-02T00:00:00Z");
        tallies.visited(bees, ada, "2026-11-12T00:00:00Z");
        tallies.count_visitors();

        let visits = Series::Measure(Measure::Visits);
        check!(tallies.totals[&(visits, bees)].all_time == 1);
        check!(tallies.days[&(bees, "2026-11-02".to_string())].visits == 1);
    }

    #[test]
    fn a_distribution_holds_only_projects_with_any() {
        let mut tallies = tallies();
        let saves = Series::Measure(Measure::Saves);

        tallies.count(saves.clone(), BEES.parse().unwrap(), "2026-11-16", 3);
        tallies.count(saves.clone(), MOTHS.parse().unwrap(), "2020-11-16", 1);

        let distributions = tallies.distributions();
        check!(distributions[&(saves.key(), "all_time")] == [1.0, 3.0]);
        check!(distributions[&(saves.key(), "last_30")] == [3.0]);
    }

    #[test]
    fn a_deleted_account_is_named_by_no_row_though_its_logs_count() {
        let mut tallies = tallies();
        let bees: Ulid = BEES.parse().unwrap();
        let (ada, bea): (Ulid, Ulid) = (ADA.parse().unwrap(), BEA.parse().unwrap());

        for user in [ada, bea] {
            tallies.viewers.insert((bees, user), 2);
            tallies
                .participants
                .push((bees, user, 3, "2026-11-16T00:00:00Z".to_string()));
        }
        tallies.forgotten.insert(ada);

        let rows = Rows::of(&tallies).unwrap();
        check!(rows.viewers == [(BEES.to_string(), BEA.to_string(), 2)]);
        check!(rows.participants.len() == 1);
        check!(rows.participants[0].1 == BEA);
    }
}
