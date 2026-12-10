//! `/projects/<slug>/stats`: how a project is doing, for the people who may
//! edit it and for SciStarter's staff, laid out as orrery's Stats tab is:
//! its figures all told and over the last 30 days, day by day ([`chart`]),
//! its shares, what the people who clicked through to its site said they
//! did then, its contributions, and who viewed it.
//!
//! The numbers are as of now, by UTC day, as orrery's are: the log service
//! (`log.project_stats`) adds what has happened since its daily snapshot to
//! the snapshot's, and this module turns them into what the page draws.
//! Every chart is drawn here as SVG, so the page loads no charting script.

pub mod chart;
pub mod slugs;

use anyhow::Error;
use common::{
    message::{
        dashboard::EntitySummary,
        project_stats::{
            Comparison, DayCounts, Feedback, Measure, ProjectStats, ProjectStatsRequest,
            ProjectStatsResponse, Window, WrittenReason, WrittenReasonsRequest,
        },
    },
    service::request,
    shared::db,
};
use jiff::civil::Date;
use poem::{
    IntoResponse, Response, handler,
    http::StatusCode,
    web::{Path, Query},
};
use sailfish::TemplateOnce;
use serde::Deserialize;
use std::collections::HashMap;
use ulid::Ulid;

use self::chart::Series;
use crate::{
    component::Head,
    dashboard::entity_summary,
    middleware::authorization::Authenticated,
    number::thousands,
    profile::{PublicName, public_names},
    project::editor_nav::{EditorFrame, EditorPage, Gate, gate},
};

/// Whether each figure is shown beside every project's. The log service
/// works the comparisons out regardless, so showing them again is this
/// switch alone.
const COMPARISONS_SHOWN: bool = false;

/// How many reasons for not joining, given in someone's own words, are
/// listed.
const WRITTEN_SHOWN: u32 = 25;

/// The path of a project's stats page.
fn path(slug: &str) -> String {
    EditorPage::Stats.path(slug)
}

/// How many days a day-by-day chart covers.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
pub enum Days {
    #[default]
    #[serde(rename = "30")]
    Thirty,
    #[serde(rename = "90")]
    Ninety,
}

impl Days {
    const ALL: [Days; 2] = [Days::Thirty, Days::Ninety];

    fn count(self) -> usize {
        match self {
            Days::Thirty => 30,
            Days::Ninety => 90,
        }
    }

    fn key(self) -> &'static str {
        match self {
            Days::Thirty => "30",
            Days::Ninety => "90",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Days::Thirty => "Last 30 days",
            Days::Ninety => "Last 90 days",
        }
    }
}

/// Over how long shares are counted.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
pub enum ShareSpan {
    #[default]
    #[serde(rename = "all")]
    AllTime,
    #[serde(rename = "30")]
    Month,
}

impl ShareSpan {
    const ALL: [ShareSpan; 2] = [ShareSpan::AllTime, ShareSpan::Month];

    fn key(self) -> &'static str {
        match self {
            ShareSpan::AllTime => "all",
            ShareSpan::Month => "30",
        }
    }

    fn label(self) -> &'static str {
        match self {
            ShareSpan::AllTime => "All time",
            ShareSpan::Month => "Last 30 days",
        }
    }
}

/// What the page shows: the span of each chart.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct View {
    days: Days,
    shares: ShareSpan,
    contributions: Days,
}

impl View {
    fn url(&self, slug: &str) -> String {
        let mut query = url::form_urlencoded::Serializer::new(String::new());
        if self.days != Days::default() {
            query.append_pair("days", self.days.key());
        }
        if self.shares != ShareSpan::default() {
            query.append_pair("shares", self.shares.key());
        }
        if self.contributions != Days::default() {
            query.append_pair("contributions", self.contributions.key());
        }
        let query = query.finish();
        if query.is_empty() {
            path(slug)
        } else {
            format!("{}?{query}", path(slug))
        }
    }

    fn with_days(self, days: Days) -> View {
        View { days, ..self }
    }

    fn with_shares(self, shares: ShareSpan) -> View {
        View { shares, ..self }
    }

    fn with_contributions(self, contributions: Days) -> View {
        View {
            contributions,
            ..self
        }
    }
}

#[handler]
pub async fn page(
    Path(slug): Path<String>,
    Query(view): Query<View>,
    Authenticated(user_info): Authenticated,
) -> Result<Response, Error> {
    let here = path(&slug);

    let (user_info, project_id) = match gate(&slug, &here, user_info).await? {
        Gate::Open {
            user,
            target: project_id,
        } => (user, project_id),
        Gate::Closed(response) => return Ok(response),
    };

    let project = sqlx::query!(
        r#"SELECT "name", "is_affiliate" AS "is_affiliate: bool"
           FROM "projects" WHERE "project_id" = ?"#,
        project_id.to_string(),
    )
    .fetch_optional(db())
    .await?;

    let Some(project) = project else {
        return Ok(StatusCode::NOT_FOUND.into_response());
    };

    let response: ProjectStatsResponse = request(
        "log.project_stats",
        ProjectStatsRequest {
            project_id,
            slugs: slugs::of_project(project_id).await?,
        },
    )
    .await?;

    let stats = match response {
        ProjectStatsResponse::Ready(stats) => {
            Some(StatsView::of(*stats, project_id, project.is_affiliate, view).await?)
        }
        ProjectStatsResponse::Pending => None,
    };

    EditorFrame::of(
        &slug,
        project_id,
        EditorPage::Stats,
        "Project Stats",
        project.name,
        StatsContent {
            slug: slug.clone(),
            view,
            stats,
        },
    )
    .await
    .respond(here, Head::default(), user_info)
    .await
}

#[derive(TemplateOnce)]
#[template(path = "pages/project_stats_content.stpl.html")]
struct StatsContent {
    slug: String,
    view: View,
    /// `None` while the log service works out the snapshot the figures
    /// build on, which it does only when a deploy has changed what the
    /// snapshot holds.
    stats: Option<StatsView>,
}

/// Everything the page draws.
struct StatsView {
    all_time: Vec<Card>,
    last_month: Vec<Card>,
    days: Vec<Date>,
    views: Vec<i64>,
    visits: Vec<i64>,
    saves: Vec<i64>,
    shares: Shares,
    feedback: Feedback,
    written: Vec<Written>,
    contributions: Option<ContributionsSection>,
    audience: AudienceView,
}

impl StatsView {
    async fn of(
        stats: ProjectStats,
        project_id: Ulid,
        is_affiliate: bool,
        view: View,
    ) -> Result<StatsView, Error> {
        let today: Date = stats.today.parse()?;
        let (days, daily) = last_days(&stats.days, today, view.days.count());
        let figure = |measure, window| stats.comparison(measure, window).copied();
        let contributed = figure(Measure::Contributions, Window::AllTime)
            .is_some_and(|comparison| comparison.value > 0.0);

        let contributions = if is_affiliate || contributed {
            let (days, daily) = last_days(&stats.days, today, view.contributions.count());
            Some(ContributionsSection {
                cards: contribution_cards(&stats),
                days,
                daily: daily.iter().map(|day| day.contributions).collect(),
            })
        } else {
            None
        };

        let (written, audience) =
            tokio::try_join!(Written::of(project_id), AudienceView::of(&stats))?;

        Ok(StatsView {
            all_time: activity_cards(&stats, Window::AllTime),
            last_month: activity_cards(&stats, Window::Last30),
            views: daily.iter().map(|day| day.views).collect(),
            visits: daily.iter().map(|day| day.visits).collect(),
            saves: daily.iter().map(|day| day.saves).collect(),
            days,
            shares: Shares::of(&stats),
            feedback: stats.feedback.clone(),
            written,
            contributions,
            audience,
        })
    }
}

/// The `count` days ending `today`, oldest first, and the counts of each,
/// none on a day the log service gave no counts for.
fn last_days(known: &[DayCounts], today: Date, count: usize) -> (Vec<Date>, Vec<DayCounts>) {
    let by_day: HashMap<&str, &DayCounts> =
        known.iter().map(|day| (day.day.as_str(), day)).collect();
    let days: Vec<Date> = (0..count as i64)
        .rev()
        .filter_map(|back| today.checked_sub(jiff::Span::new().days(back)).ok())
        .collect();
    let counts = days
        .iter()
        .map(|day| {
            let key = day.to_string();
            by_day.get(key.as_str()).map_or_else(
                || DayCounts {
                    day: key.clone(),
                    ..DayCounts::default()
                },
                |counts| (*counts).clone(),
            )
        })
        .collect();
    (days, counts)
}

/// A figure, shown big, with what it counts.
struct Card {
    label: &'static str,
    about: &'static str,
    count: i64,

    /// How it compares with other projects', while that's shown.
    comparison: Option<Comparison>,
}

impl Card {
    fn of(
        stats: &ProjectStats,
        measure: Measure,
        window: Window,
        label: &'static str,
        about: &'static str,
    ) -> Card {
        let comparison = stats
            .comparison(measure, window)
            .copied()
            .unwrap_or_default();
        Card {
            label,
            about,
            count: comparison.value as i64,
            comparison: COMPARISONS_SHOWN.then_some(comparison),
        }
    }
}

fn activity_cards(stats: &ProjectStats, window: Window) -> Vec<Card> {
    vec![
        Card::of(
            stats,
            Measure::Views,
            window,
            "Views",
            "Times your project's page on SciStarter was viewed",
        ),
        Card::of(
            stats,
            Measure::Visits,
            window,
            "Visits",
            "People who clicked through from your SciStarter page to your website",
        ),
        Card::of(
            stats,
            Measure::Saves,
            window,
            "Saves",
            "People who saved your project to their SciStarter dashboard",
        ),
        Card::of(
            stats,
            Measure::Joins,
            window,
            "Joins",
            "People who said in their dashboard that they joined, or whom your project confirmed through our Participant API",
        ),
    ]
}

fn contribution_cards(stats: &ProjectStats) -> Vec<Card> {
    vec![
        Card::of(
            stats,
            Measure::Contributions,
            Window::AllTime,
            "All time",
            "Contributions reported all told",
        ),
        Card::of(
            stats,
            Measure::Contributions,
            Window::Last7,
            "Last 7 days",
            "Contributions reported in the last 7 days",
        ),
        Card::of(
            stats,
            Measure::Contributions,
            Window::Last30,
            "Last 30 days",
            "Contributions reported in the last 30 days",
        ),
    ]
}

/// The project's contributions, if its affiliate tools report them.
struct ContributionsSection {
    cards: Vec<Card>,
    days: Vec<Date>,
    daily: Vec<i64>,
}

/// The networks the share buttons offer, as the share log names them, in
/// the order they're listed.
const OFFERED: [&str; 4] = ["facebook", "twitter", "linkedin", "instagram"];

/// A network, as the share log names it, as the page names it.
fn network_label(network: &str) -> String {
    match network {
        "facebook" => "Facebook".to_owned(),
        "twitter" => "X (Twitter)".to_owned(),
        "linkedin" => "LinkedIn".to_owned(),
        "instagram" => "Instagram".to_owned(),
        "pinterest" => "Pinterest".to_owned(),
        other => {
            let mut letters = other.chars();
            letters
                .next()
                .map(|first| first.to_uppercase().chain(letters).collect())
                .unwrap_or_default()
        }
    }
}

/// How many times the project was shared to each network: all told, and in
/// the last 30 days.
struct Shares {
    total: i64,
    recent: i64,
    /// The networks worth listing: those offered, and any other it was ever
    /// shared to.
    listed: Vec<(String, i64, i64)>,
}

impl Shares {
    fn of(stats: &ProjectStats) -> Shares {
        let counts = |window| -> HashMap<String, i64> {
            stats
                .shares(window)
                .map(|shares| {
                    shares
                        .platforms
                        .iter()
                        .map(|(network, comparison)| (network.clone(), comparison.value as i64))
                        .collect()
                })
                .unwrap_or_default()
        };
        let (all, recent) = (counts(Window::AllTime), counts(Window::Last30));

        let mut others: Vec<&String> = all
            .iter()
            .filter(|(network, count)| !OFFERED.contains(&network.as_str()) && **count > 0)
            .map(|(network, _)| network)
            .collect();
        others.sort();

        let listed = OFFERED
            .iter()
            .map(|network| network.to_string())
            .chain(others.into_iter().cloned())
            .map(|network| {
                let count =
                    |counts: &HashMap<String, i64>| counts.get(&network).copied().unwrap_or(0);
                (network_label(&network), count(&all), count(&recent))
            })
            .collect();

        Shares {
            total: all.values().sum(),
            recent: recent.values().sum(),
            listed,
        }
    }
}

/// A reason someone gave in their own words for not joining.
struct Written {
    /// RFC 3339, and as the page shows its day.
    when: String,
    day: String,
    reason: String,

    /// Who gave it, as the public sees them, and their profile, if it's
    /// public.
    name: String,
    profile: Option<String>,
}

impl Written {
    /// The latest few written reasons for not joining `project_id`, newest
    /// first.
    async fn of(project_id: Ulid) -> Result<Vec<Written>, Error> {
        let reasons: Vec<WrittenReason> = request(
            "user.stats.written_reasons",
            WrittenReasonsRequest {
                project_id,
                limit: WRITTEN_SHOWN,
            },
        )
        .await?;

        let ids: Vec<Ulid> = reasons.iter().map(|written| written.user_id).collect();
        let names = public_names(&ids).await?;

        // Those whose accounts are gone are left out, as orrery's are.
        Ok(reasons
            .into_iter()
            .filter_map(|written| {
                let PublicName { name, link } = names.get(&written.user_id)?.clone();
                let day = written
                    .when
                    .parse::<jiff::Timestamp>()
                    .map(|when| when.strftime("%b %-d, %Y").to_string())
                    .unwrap_or_default();
                Some(Written {
                    when: written.when,
                    day,
                    reason: written.reason,
                    name,
                    profile: link,
                })
            })
            .collect())
    }
}

/// Who viewed the page, as the snapshot worked it out.
struct AudienceView {
    members: i64,
    /// The day it was worked out, as the page names it.
    day: String,
    genders: Vec<(&'static str, i64)>,
    ages: Vec<(&'static str, i64)>,
    elsewhere: Vec<Elsewhere>,
}

/// A published project the members who viewed this one also viewed.
struct Elsewhere {
    name: String,
    link: String,
    image: Option<String>,
    members: i64,
}

impl AudienceView {
    async fn of(stats: &ProjectStats) -> Result<AudienceView, Error> {
        let audience = &stats.audience;
        let ids: Vec<String> = audience
            .also_viewed
            .iter()
            .map(|(id, _)| id.to_string())
            .collect();
        let summaries: HashMap<Ulid, EntitySummary> = entity_summary::lookup_batch(&ids)
            .await?
            .into_iter()
            .map(|summary| (summary.id, summary))
            .collect();

        Ok(AudienceView {
            members: audience.members,
            day: stats
                .snapshot_built
                .parse::<jiff::Timestamp>()?
                .to_zoned(jiff::tz::TimeZone::UTC)
                .strftime("%B %-d, %Y")
                .to_string(),
            genders: audience
                .by_gender
                .iter()
                .map(|(gender, count)| (gender.label(), *count))
                .collect(),
            ages: audience
                .by_age
                .iter()
                .map(|(age, count)| (age.label(), *count))
                .collect(),
            // In the order the log service ranked them, most first.
            elsewhere: audience
                .also_viewed
                .iter()
                .filter_map(|(id, members)| {
                    let summary = summaries.get(id)?;
                    Some(Elsewhere {
                        name: summary.name.clone(),
                        link: entity_summary::entity_link(summary),
                        image: summary.image.clone(),
                        members: *members,
                    })
                })
                .collect(),
        })
    }
}

/// A labelled count, as a bar as long as its share of the longest.
struct Bar {
    label: String,
    count: i64,

    /// Of the longest bar's, in percent.
    length: f64,
}

/// Counts, as a list of bars.
#[derive(TemplateOnce)]
#[template(path = "pages/project_stats_bars.stpl.html")]
struct Bars {
    /// What they count, for those who can't see them.
    label: &'static str,
    rows: Vec<Bar>,
}

fn bars<L: Into<String>>(label: &'static str, counts: impl IntoIterator<Item = (L, i64)>) -> Bars {
    let counts: Vec<(String, i64)> = counts
        .into_iter()
        .map(|(label, count)| (label.into(), count))
        .collect();
    let longest = counts
        .iter()
        .map(|(_, count)| *count)
        .max()
        .unwrap_or(0)
        .max(1);
    Bars {
        label,
        rows: counts
            .into_iter()
            .map(|(label, count)| Bar {
                label,
                count,
                length: 100.0 * count as f64 / longest as f64,
            })
            .collect(),
    }
}

/// A [`Card`] as the page draws it.
#[derive(TemplateOnce)]
#[template(path = "pages/project_stats_card.stpl.html")]
struct CardInclude<'a> {
    card: &'a Card,
}

#[cfg(test)]
mod tests {
    use super::*;
    use assert2::check;

    #[test]
    fn a_view_is_where_it_says_and_no_more() {
        check!(View::default().url("inspector") == "/projects/inspector/stats");
        let view = View::default()
            .with_days(Days::Ninety)
            .with_shares(ShareSpan::Month)
            .with_contributions(Days::Ninety);
        check!(
            view.url("inspector") == "/projects/inspector/stats?days=90&shares=30&contributions=90"
        );
    }

    #[test]
    fn bars_run_as_long_as_their_share_of_the_longest() {
        let shown = bars("x", [("a", 4), ("b", 1), ("c", 0)]).rows;
        check!(shown[0].length == 100.0);
        check!(shown[1].length == 25.0);
        check!(shown[2].length == 0.0);
        check!(bars("x", [("a", 0)]).rows[0].length == 0.0);
    }

    #[test]
    fn the_days_shown_end_today_and_fill_the_gaps() {
        let known = [DayCounts {
            day: "2026-11-15".to_owned(),
            views: 3,
            ..DayCounts::default()
        }];
        let (days, counts) = last_days(&known, Date::constant(2026, 11, 16), 3);
        check!(
            days == [
                Date::constant(2026, 11, 14),
                Date::constant(2026, 11, 15),
                Date::constant(2026, 11, 16)
            ]
        );
        check!(counts.iter().map(|day| day.views).collect::<Vec<_>>() == [0, 3, 0]);
    }

    #[test]
    fn shares_list_every_network_offered_and_any_other_used() {
        let shared =
            |platforms: Vec<(&str, f64)>, window| common::message::project_stats::ShareStats {
                window,
                total: 0,
                platforms: platforms
                    .into_iter()
                    .map(|(name, value)| {
                        (
                            name.to_owned(),
                            Comparison {
                                value,
                                ..Comparison::default()
                            },
                        )
                    })
                    .collect(),
            };
        let stats = ProjectStats {
            today: "2026-11-16".to_owned(),
            snapshot_built: "2026-11-16T02:00:00Z".to_owned(),
            measures: Vec::new(),
            days: Vec::new(),
            shares: vec![
                shared(
                    vec![("facebook", 2.0), ("pinterest", 1.0), ("myspace", 0.0)],
                    Window::AllTime,
                ),
                shared(vec![("facebook", 1.0)], Window::Last30),
            ],
            audience: Default::default(),
            feedback: Default::default(),
        };
        let shares = Shares::of(&stats);
        check!(shares.total == 3);
        check!(shares.recent == 1);
        let names: Vec<&str> = shares
            .listed
            .iter()
            .map(|(name, _, _)| name.as_str())
            .collect();
        check!(
            names
                == [
                    "Facebook",
                    "X (Twitter)",
                    "LinkedIn",
                    "Instagram",
                    "Pinterest"
                ]
        );
        check!(shares.listed[0] == ("Facebook".to_owned(), 2, 1));
    }
}
