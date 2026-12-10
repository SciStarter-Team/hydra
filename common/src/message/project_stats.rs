//! A project's stats page, as its editors and SciStarter's staff read it,
//! and the feeds the log service gathers it from.
//!
//! The figures are as of now, by UTC day, as orrery's are. The log service
//! builds a snapshot of every project's numbers once a day
//! (`log-service/src/project_stats.rs`), since what each project is compared
//! with is the same for every project and costs the same to work out for one
//! as for all, and reading a project's whole history from the logs costs
//! seconds. A request then adds what has been logged since the snapshot's
//! last day, and asks the user service for the figures it holds, which it
//! reads as they stand.
//!
//! The paged feeds below are what the snapshot asks the services that own
//! the rest of the data for: the frontend for which slugs name which
//! project, and the user service for joins, saves and who the viewers are.
//! Each is paged by a cursor, since a whole feed does not fit in one NATS
//! message.

use serde::{Deserialize, Serialize};
use ulid::Ulid;

/// The `link_type` of a click through a project page's Visit button to the
/// project's own site, in the `clickthroughs` log.
pub const VISIT_LINK_TYPE: &str = "visit";

/// The `link_type` the join sync logs orrery's visits under: each of
/// orrery's joins began as the visit its Visit button recorded, one per
/// account and project.
pub const ORRERY_VISIT_LINK_TYPE: &str = "join";

/// One page of a feed: the rows after `after`, in the feed's order, at most
/// `limit` of them. The service answering may send fewer, to fit its answer
/// in one NATS message, so only an empty page ends the feed.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PageRequest<K> {
    pub after: Option<K>,
    pub limit: u32,
}

impl<K> PageRequest<K> {
    pub fn first(limit: u32) -> PageRequest<K> {
        PageRequest { after: None, limit }
    }
}

/// The slug of the entity a site path addresses: `/projects/<slug>`, or the
/// bare `/<slug>` projects were served at before they had a prefix (and are
/// still redirected from). Lowercase, since slugs are matched without
/// regard to case. `None` for a path that addresses no single entity, such as
/// `/`, `/projects/<slug>/stats` or `/-admin/users`.
pub fn page_slug(path: &str) -> Option<String> {
    let path = path.split(['?', '#']).next()?.trim_end_matches('/');
    let rest = path
        .strip_prefix("/projects/")
        .or_else(|| path.strip_prefix('/'))?;

    if rest.is_empty() || rest.contains('/') || rest.starts_with('-') {
        return None;
    }

    Some(rest.to_lowercase())
}

/// The slugs a project has been known by, as `frontend.entity.project_slugs`
/// gives them: its current slug and every slug that redirects to it, which
/// is what a project renamed since a view or a click was logged is found
/// by. Paged by `project_id`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProjectSlugs {
    pub project_id: Ulid,
    pub published: bool,
    /// Lowercase, without any path prefix.
    pub slugs: Vec<String>,
}

/// One account's join to one project, as `user.stats.joins` gives it.
/// Paged by `(user_id, project_id)`, the table's primary key, so that each
/// page is one seek.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct JoinPair {
    pub project_id: Ulid,
    pub user_id: Ulid,
    /// When the account joined, RFC 3339.
    pub when: String,
}

/// One account's current save of one project, as `user.stats.saves` gives
/// it. Paged by `(user_id, project_id)`, the table's primary key, so that
/// each page is one seek; the log service counts them by day.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Save {
    pub user_id: Ulid,
    pub project_id: Ulid,
    /// The UTC day it was made, `YYYY-MM-DD`.
    pub day: String,
}

/// What a project's stats say about one account that might view it, as
/// `user.stats.people` gives it. Only accounts with something to say are
/// listed: a gender, a birthday, or being staff, whose views are left out
/// of the audience as orrery left them out. Paged by `user_id`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Person {
    pub user_id: Ulid,
    pub gender: Gender,
    /// `YYYY-MM-DD`.
    pub birthday: Option<String>,
    pub is_staff: bool,
}

/// The genders the profile form offers, plus not having said.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Gender {
    Female,
    Male,
    AnotherIdentity,
    PreferNotToSay,
    Unknown,
}

impl Gender {
    pub const ALL: [Gender; 5] = [
        Gender::Female,
        Gender::Male,
        Gender::AnotherIdentity,
        Gender::PreferNotToSay,
        Gender::Unknown,
    ];

    /// The gender a profile's `gender` column records. The column is free
    /// text, so anything the form does not offer is unknown.
    pub fn from_profile(value: Option<&str>) -> Gender {
        match value.map(str::trim) {
            Some("Female") => Gender::Female,
            Some("Male") => Gender::Male,
            Some("Another identity") => Gender::AnotherIdentity,
            Some("Prefer not to say") => Gender::PreferNotToSay,
            _ => Gender::Unknown,
        }
    }

    /// The name the gender is stored under.
    pub fn key(self) -> &'static str {
        match self {
            Gender::Female => "female",
            Gender::Male => "male",
            Gender::AnotherIdentity => "another",
            Gender::PreferNotToSay => "prefer_not",
            Gender::Unknown => "unknown",
        }
    }

    /// The gender stored under `key`; unknown for a name no gender has.
    pub fn from_key(key: &str) -> Gender {
        Gender::ALL
            .into_iter()
            .find(|gender| gender.key() == key)
            .unwrap_or(Gender::Unknown)
    }

    pub fn label(self) -> &'static str {
        match self {
            Gender::Female => "Female",
            Gender::Male => "Male",
            Gender::AnotherIdentity => "Another identity",
            Gender::PreferNotToSay => "Prefer not to say",
            Gender::Unknown => "Not given",
        }
    }
}

/// The age groups orrery's stats divided viewers into.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum AgeGroup {
    Under18,
    From18To24,
    From25To34,
    From35To44,
    From45To54,
    From55To64,
    From65,
    Unknown,
}

impl AgeGroup {
    pub const ALL: [AgeGroup; 8] = [
        AgeGroup::Under18,
        AgeGroup::From18To24,
        AgeGroup::From25To34,
        AgeGroup::From35To44,
        AgeGroup::From45To54,
        AgeGroup::From55To64,
        AgeGroup::From65,
        AgeGroup::Unknown,
    ];

    /// The group of someone born on `birthday` (`YYYY-MM-DD`), as of `on`
    /// (`YYYY-MM-DD`). A birthday that does not parse is unknown.
    pub fn of(birthday: Option<&str>, on: &str) -> AgeGroup {
        let Some((born, today)) = birthday.and_then(ymd).zip(ymd(on)) else {
            return AgeGroup::Unknown;
        };

        let mut age = today.0 - born.0;
        if (today.1, today.2) < (born.1, born.2) {
            age -= 1;
        }

        match age {
            ..0 => AgeGroup::Unknown,
            0..18 => AgeGroup::Under18,
            18..25 => AgeGroup::From18To24,
            25..35 => AgeGroup::From25To34,
            35..45 => AgeGroup::From35To44,
            45..55 => AgeGroup::From45To54,
            55..65 => AgeGroup::From55To64,
            _ => AgeGroup::From65,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            AgeGroup::Under18 => "Under 18",
            AgeGroup::From18To24 => "18–24",
            AgeGroup::From25To34 => "25–34",
            AgeGroup::From35To44 => "35–44",
            AgeGroup::From45To54 => "45–54",
            AgeGroup::From55To64 => "55–64",
            AgeGroup::From65 => "65 and over",
            AgeGroup::Unknown => "Not given",
        }
    }
}

/// Year, month and day of a `YYYY-MM-DD` date, or of the date a longer
/// timestamp starts with.
fn ymd(date: &str) -> Option<(i32, u32, u32)> {
    let mut parts = date.get(..10)?.splitn(3, '-');
    let year = parts.next()?.parse().ok()?;
    let month = parts.next()?.parse().ok()?;
    let day = parts.next()?.parse().ok()?;
    Some((year, month, day))
}

/// `log.project_stats`: the stats page of one project.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProjectStatsRequest {
    pub project_id: Ulid,
    /// Every slug the project has been known by, as
    /// `frontend.entity.project_slugs` gives them: what its page's views
    /// and clicks since the snapshot are found by.
    pub slugs: Vec<String>,
}

/// What `log.project_stats` answers. `Pending` until the first snapshot has
/// been built.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum ProjectStatsResponse {
    Pending,
    Ready(Box<ProjectStats>),
}

/// The numbers a project's stats page shows, as of now.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProjectStats {
    /// The UTC day the figures are as of, `YYYY-MM-DD`. Windows and `days`
    /// end with it.
    pub today: String,
    /// When the snapshot was built, RFC 3339: when who viewed the page, and
    /// what every project's figures are, were worked out.
    pub snapshot_built: String,
    pub measures: Vec<MeasureStats>,
    /// The last 90 days, oldest first, ending with `today`.
    pub days: Vec<DayCounts>,
    pub shares: Vec<ShareStats>,
    pub audience: Audience,
    pub feedback: Feedback,
}

impl ProjectStats {
    /// How the project compares in `measure` over `window`, if that pair is
    /// one the page shows.
    pub fn comparison(&self, measure: Measure, window: Window) -> Option<&Comparison> {
        self.measures
            .iter()
            .find(|stats| stats.measure == measure && stats.window == window)
            .map(|stats| &stats.comparison)
    }

    /// The shares over `window`.
    pub fn shares(&self, window: Window) -> Option<&ShareStats> {
        self.shares.iter().find(|shares| shares.window == window)
    }
}

/// Something counted per project.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Measure {
    /// Views of the project's page.
    Views,
    /// Clicks through to the project's own site.
    Visits,
    /// Saves to a dashboard that are still saved.
    Saves,
    /// Accounts that have joined.
    Joins,
    /// Contributions reported for the project, one per repetition.
    Contributions,
}

impl Measure {
    pub const ALL: [Measure; 5] = [
        Measure::Views,
        Measure::Visits,
        Measure::Saves,
        Measure::Joins,
        Measure::Contributions,
    ];

    pub fn key(self) -> &'static str {
        match self {
            Measure::Views => "views",
            Measure::Visits => "visits",
            Measure::Saves => "saves",
            Measure::Joins => "joins",
            Measure::Contributions => "contributions",
        }
    }
}

/// A span of days a measure is counted over, ending today.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Window {
    AllTime,
    Last30,
    Last7,
}

impl Window {
    pub fn key(self) -> &'static str {
        match self {
            Window::AllTime => "all_time",
            Window::Last30 => "last_30",
            Window::Last7 => "last_7",
        }
    }

    /// How many days the window holds; `None` for all of them.
    pub fn days(self) -> Option<u32> {
        match self {
            Window::AllTime => None,
            Window::Last30 => Some(30),
            Window::Last7 => Some(7),
        }
    }
}

/// One project's figure for a measure, beside the same figure for every
/// project that has any of it, as orrery's stats compared them
/// (`orrery/math.py`). The project's own figure is as of now; every
/// project's are as of the snapshot.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub struct Comparison {
    pub value: f64,
    pub median: f64,
    pub mean: f64,
    pub max: f64,
    /// The share of the other projects' figures below this one, 0 to 100.
    pub percentile: f64,
}

impl Comparison {
    /// `value` against `domain`, which must be sorted ascending. An empty
    /// domain compares as zeros.
    pub fn against(value: f64, domain: &[f64]) -> Comparison {
        if domain.is_empty() {
            return Comparison {
                value,
                ..Comparison::default()
            };
        }

        let len = domain.len();
        let middle = len / 2;
        let median = if len % 2 == 0 {
            (domain[middle - 1] + domain[middle]) / 2.0
        } else {
            domain[middle]
        };
        let below = domain.partition_point(|&other| other < value);

        Comparison {
            value,
            median,
            mean: domain.iter().sum::<f64>() / len as f64,
            max: domain[len - 1],
            percentile: 100.0 * below as f64 / len as f64,
        }
    }
}

/// How a project compares in one measure over one window.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MeasureStats {
    pub measure: Measure,
    pub window: Window,
    pub comparison: Comparison,
}

/// A project's counts for one UTC day.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct DayCounts {
    /// `YYYY-MM-DD`.
    pub day: String,
    pub views: i64,
    pub visits: i64,
    pub saves: i64,
    pub contributions: i64,
}

/// How often a project was shared over one window, by platform.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ShareStats {
    pub window: Window,
    pub total: i64,
    /// Every platform anything has been shared to, as the share log spells
    /// it (`facebook`, `pinterest`, ...). The log keeps platforms orrery
    /// offered and hydra does not, so they are not a closed set.
    pub platforms: Vec<(String, Comparison)>,
}

/// Who views a project: the signed-in accounts other than staff that have
/// viewed it, counted as people, as orrery counts them.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Audience {
    pub members: i64,
    pub by_gender: Vec<(Gender, i64)>,
    pub by_age: Vec<(AgeGroup, i64)>,
    /// The published projects most of them have also viewed, with how many
    /// of them viewed each, most first.
    pub also_viewed: Vec<(Ulid, i64)>,
}

/// What the people who went to a project's site said they did then, as
/// orrery's joins record it: everyone who joined it, everyone who said they
/// didn't (and why), and the accounts that clicked through and have said
/// neither.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Feedback {
    pub joined: i64,
    pub did_not_join: i64,
    pub unsaid: i64,
    /// How many of those who didn't join gave each of the reasons offered,
    /// every one of them listed.
    pub reasons: Vec<(Reason, i64)>,
}

impl Feedback {
    pub fn total(&self) -> i64 {
        self.joined + self.did_not_join + self.unsaid
    }

    /// `count`'s share of them all, in whole percent.
    pub fn percent(&self, count: i64) -> i64 {
        match self.total() {
            0 => 0,
            total => (count * 100 + total / 2) / total,
        }
    }
}

/// Why someone who went to a project's site didn't join it, as the
/// dashboard asks: one of these, or in their own words. Orrery's
/// `Join.reason` keeps the code, or the words.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Reason {
    NotInterested,
    TooComplicated,
    Timing,
    NoData,
    Materials,
    Website,
    NotSay,
}

impl Reason {
    pub const ALL: [Reason; 7] = [
        Reason::NotInterested,
        Reason::TooComplicated,
        Reason::Timing,
        Reason::NoData,
        Reason::Materials,
        Reason::Website,
        Reason::NotSay,
    ];

    /// As a reason is stored.
    pub fn code(self) -> &'static str {
        match self {
            Reason::NotInterested => "not-interested",
            Reason::TooComplicated => "too-complicated",
            Reason::Timing => "timing",
            Reason::NoData => "no-data",
            Reason::Materials => "materials",
            Reason::Website => "website",
            Reason::NotSay => "not-say",
        }
    }

    /// The reason stored as `reason`, unless it's someone's own words.
    pub fn of(reason: &str) -> Option<Reason> {
        Reason::ALL.into_iter().find(|each| each.code() == reason)
    }

    pub fn label(self) -> &'static str {
        match self {
            Reason::NotInterested => "I was not interested in this project",
            Reason::TooComplicated => "The project seemed too complicated",
            Reason::Timing => "It was the wrong time of year",
            Reason::NoData => "There was no data around me to collect",
            Reason::Materials => "I did not have access to the materials required",
            Reason::Website => "The website was confusing",
            Reason::NotSay => "I can't remember or I'd rather not say",
        }
    }
}

/// Someone's word that they didn't join a project, as `user.stats.declines`
/// gives it. Paged by `(user_id, project_id)`, the table's primary key.
/// Why they didn't is read per project, as it stands (`user.stats.project`).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Decline {
    pub user_id: Ulid,
    pub project_id: Ulid,
}

/// `log.user_clickthroughs`, asked with an account's id: every project
/// whose site the account has clicked through to, by the rule a project's
/// visits are counted by, each with when they first did. A click from a
/// project's page is given by the page's path, for the frontend to resolve
/// as [`page_slug`] does; one from an exchange's page by the project's id.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ClickedThrough {
    pub from_pages: Vec<FirstClick>,
    pub from_exchanges: Vec<FirstClick>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FirstClick {
    /// A page's path, or a project's id.
    pub at: String,
    /// RFC 3339.
    pub when: String,
}

/// `user.stats.project`: the figures of one project that the user service
/// holds, read as they stand: its saves and joins, and what those who said
/// they didn't join said; with which accounts have answered since the
/// snapshot's last day, and which of `visitors` have answered at all, for
/// the log service to count who hasn't said by.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProjectFiguresRequest {
    pub project_id: Ulid,
    /// The first day whose saves and joins are given day by day,
    /// `YYYY-MM-DD`.
    pub from_day: String,
    /// The first day after the snapshot's last, `YYYY-MM-DD`: the accounts
    /// that joined or said they didn't on it or later are listed.
    pub answered_from: String,
    /// The accounts that first clicked through since the snapshot.
    pub visitors: Vec<Ulid>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ProjectFigures {
    /// The project's current saves, by the UTC day each was made.
    pub saves: DayTally,
    /// The accounts that have joined it, by the UTC day each joined.
    pub joins: DayTally,
    /// Those who said they didn't join it and haven't joined it.
    pub did_not_join: i64,
    /// How many of them gave each of the reasons offered, every one of them
    /// listed.
    pub reasons: Vec<(Reason, i64)>,
    /// The accounts that joined or said they didn't from `answered_from` on.
    pub answered_since: Vec<Ulid>,
    /// Those of `visitors` that have joined or said they didn't.
    pub answered: Vec<Ulid>,
}

/// A count all told, and day by day from a day on.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DayTally {
    pub total: i64,
    /// `YYYY-MM-DD` and the count of that day, for the days with any.
    pub by_day: Vec<(String, i64)>,
}

/// `user.stats.written_reasons`: the latest reasons for not joining a
/// project given in someone's own words, newest first.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WrittenReasonsRequest {
    pub project_id: Ulid,
    pub limit: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WrittenReason {
    pub user_id: Ulid,
    /// RFC 3339.
    pub when: String,
    pub reason: String,
}

#[cfg(test)]
mod tests {
    use super::*;
    use assert2::check;

    #[test]
    fn a_comparison_matches_orrerys_arithmetic() {
        let compared = Comparison::against(3.0, &[1.0, 2.0, 3.0, 10.0]);

        check!(compared.median == 2.5);
        check!(compared.mean == 4.0);
        check!(compared.max == 10.0);
        check!(compared.percentile == 50.0);
    }

    #[test]
    fn a_comparison_with_nothing_to_compare_is_zero() {
        let compared = Comparison::against(7.0, &[]);

        check!(compared.value == 7.0);
        check!(compared.median == 0.0);
        check!(compared.percentile == 0.0);
    }

    #[test]
    fn an_age_turns_on_the_birthday() {
        check!(AgeGroup::of(Some("2008-06-15"), "2026-06-14") == AgeGroup::Under18);
        check!(AgeGroup::of(Some("2008-06-15"), "2026-06-15") == AgeGroup::From18To24);
        check!(AgeGroup::of(Some("1950-01-01"), "2026-11-17") == AgeGroup::From65);
        check!(AgeGroup::of(None, "2026-11-17") == AgeGroup::Unknown);
        check!(AgeGroup::of(Some("not a date"), "2026-11-17") == AgeGroup::Unknown);
    }

    #[test]
    fn a_page_path_names_its_slug() {
        check!(page_slug("/projects/Bee-Count") == Some(String::from("bee-count")));
        check!(page_slug("/bee-count/") == Some(String::from("bee-count")));
        check!(page_slug("/projects/bee-count?x=1") == Some(String::from("bee-count")));
        check!(page_slug("/projects/bee-count/stats") == None);
        check!(page_slug("/") == None);
        check!(page_slug("/-admin") == None);
        check!(page_slug("bee-count") == None);
    }

    #[test]
    fn a_reason_is_a_code_or_someones_own_words() {
        for reason in Reason::ALL {
            check!(Reason::of(reason.code()) == Some(reason));
        }
        check!(Reason::of("The app wouldn't install") == None);
    }

    #[test]
    fn feedback_shares_round_to_whole_percents() {
        let feedback = Feedback {
            joined: 1,
            did_not_join: 1,
            unsaid: 1,
            reasons: Vec::new(),
        };
        check!(feedback.percent(1) == 33);
        check!(Feedback::default().percent(0) == 0);
    }

    #[test]
    fn a_free_text_gender_is_unknown() {
        check!(Gender::from_profile(Some("Female")) == Gender::Female);
        check!(Gender::from_profile(Some("Events")) == Gender::Unknown);
        check!(Gender::from_profile(None) == Gender::Unknown);
    }
}
