//! Projects that may be one project listed twice. A port of orrery's
//! `orrery/staff/duplicates.py`; the rule for what matches must stay
//! identical to it.
//!
//! Each partner catalog knows its projects by its own ids, so nothing an
//! importer matches on tells it that a project new to it is one it has
//! already sent under another. When an importer adds a project,
//! [`note_possible_duplicates`] compares it with the other projects from the
//! same origin by name and by website, and records each match as a
//! [`PossibleDuplicate`] for staff to decide on. Until they do, the import
//! isn't published with its batch (`crate::staff::import_review::Hold`).
//!
//! Only the same origin: one project listed by two partners (on both
//! CitSci.org and Anecdata, say) is two listings, not a duplicate. Each is
//! the way to take part through its own partner, with that partner's
//! description and instructions (Darlene, December 2026).
//!
//! A website matches only when it names a page, not just a site: unrelated
//! projects send people to a platform's home page (inaturalist.org). Even a
//! page can be shared by projects that aren't one (a program's chapters),
//! which is why a match is only ever a question for staff.
//!
//! Until cutover orrery finds the pairs for the projects it imports, and
//! [`mirror`] copies them, decisions included; orrery keeps those copies
//! ([`CopyKeeper`]), so they are decided there. A pair found here, for a
//! project made through hydra's own API or ALA import, is hydra's to decide
//! from the start.

pub mod mirror;

use std::future::Future;
use std::str::FromStr;

use anyhow::{Error, anyhow};
use common::{
    message::log::Housekeeping, primary::CopyKeeper, service::log_activity, shared::db,
    timestring::TimeString,
};
use sqlx::SqlitePool;
use ulid::Ulid;

use super::{
    ProjectStatus,
    field::{ProjectField, ProjectFieldValue},
    field_source::FieldSource,
};
use crate::peering::LoadStorePeered;

/// What staff decided about a pair.
#[derive(Debug, Clone, Copy, PartialEq, Eq, sqlx::Type, serde::Serialize, serde::Deserialize)]
#[sqlx(type_name = "TEXT", rename_all = "lowercase")]
pub enum Resolution {
    /// Not yet decided.
    #[sqlx(rename = "")]
    Undecided,

    /// Not duplicates.
    Distinct,

    /// The later project (`project_id`) is the duplicate.
    Project,

    /// The earlier project (`matches_id`) is the duplicate.
    Matches,
}

impl Resolution {
    /// The resolution as orrery and the database spell it.
    pub fn as_str(self) -> &'static str {
        match self {
            Resolution::Undecided => "",
            Resolution::Distinct => "distinct",
            Resolution::Project => "project",
            Resolution::Matches => "matches",
        }
    }
}

impl FromStr for Resolution {
    type Err = Error;

    fn from_str(text: &str) -> Result<Resolution, Error> {
        [
            Resolution::Undecided,
            Resolution::Distinct,
            Resolution::Project,
            Resolution::Matches,
        ]
        .into_iter()
        .find(|resolution| resolution.as_str() == text)
        .ok_or_else(|| anyhow!("{text:?} is no resolution of a possible duplicate"))
    }
}

/// Two projects that may be one project listed twice: `project_id`, found
/// when it was added, and `matches_id`, the earlier project it matches.
///
/// The pair is its own key, the same on every instance. Peered, so that a
/// pair found or decided on one instance holds back the same import on all
/// of them.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct PossibleDuplicate {
    pub project_id: Ulid,
    pub matches_id: Ulid,

    /// Orrery's id for the pair, if it's a copy of one of orrery's.
    pub orrery_id: Option<i32>,

    pub same_name: bool,
    pub same_website: bool,
    pub found: TimeString,
    pub resolution: Resolution,
    pub resolved_at: Option<TimeString>,

    /// Who decided; none if nobody has, or their account is gone.
    pub resolved_by: Option<Ulid>,
}

/// A pair's key: the later project, then the earlier one it matches.
pub type PairKey = (Ulid, Ulid);

impl PossibleDuplicate {
    pub fn key(&self) -> PairKey {
        (self.project_id, self.matches_id)
    }

    /// Whether orrery keeps this pair, and so decides it, for this process.
    pub fn kept_by_orrery(&self) -> bool {
        CopyKeeper::now().orrery_owns(self.orrery_id.map(i64::from))
    }

    /// The project `resolution` marks the duplicate, if it marks one.
    pub fn duplicate_under(&self, resolution: Resolution) -> Option<Ulid> {
        match resolution {
            Resolution::Project => Some(self.project_id),
            Resolution::Matches => Some(self.matches_id),
            Resolution::Undecided | Resolution::Distinct => None,
        }
    }

    /// Save the pair in `pool`, over any already saved.
    async fn save_in(&self, pool: &SqlitePool) -> Result<(), Error> {
        let project_id = self.project_id.to_string();
        let matches_id = self.matches_id.to_string();
        let resolved_by = self.resolved_by.map(|user_id| user_id.to_string());

        sqlx::query!(
            r#"INSERT INTO "possible_duplicates"
                 ("project_id", "matches_id", "orrery_id", "same_name", "same_website",
                  "found", "resolution", "resolved_at", "resolved_by")
               VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)
               ON CONFLICT ("project_id", "matches_id") DO UPDATE SET
                 "orrery_id" = excluded."orrery_id",
                 "same_name" = excluded."same_name",
                 "same_website" = excluded."same_website",
                 "found" = excluded."found",
                 "resolution" = excluded."resolution",
                 "resolved_at" = excluded."resolved_at",
                 "resolved_by" = excluded."resolved_by""#,
            project_id,
            matches_id,
            self.orrery_id,
            self.same_name,
            self.same_website,
            self.found,
            self.resolution,
            self.resolved_at,
            resolved_by,
        )
        .execute(pool)
        .await?;

        Ok(())
    }

    /// The pair `key` in `pool`, decided or not.
    async fn read_in(
        pool: &SqlitePool,
        (project_id, matches_id): PairKey,
    ) -> Result<Option<Self>, Error> {
        let project = project_id.to_string();
        let matches = matches_id.to_string();

        let row = sqlx::query!(
            r#"SELECT "orrery_id" AS "orrery_id: i32", "same_name" AS "same_name!: bool",
                      "same_website" AS "same_website!: bool", "found" AS "found!: TimeString",
                      "resolution" AS "resolution!: Resolution",
                      "resolved_at" AS "resolved_at: TimeString", "resolved_by"
               FROM "possible_duplicates" WHERE "project_id" = ? AND "matches_id" = ?"#,
            project,
            matches,
        )
        .fetch_optional(pool)
        .await?;

        row.map(|row| {
            Ok(PossibleDuplicate {
                project_id,
                matches_id,
                orrery_id: row.orrery_id,
                same_name: row.same_name,
                same_website: row.same_website,
                found: row.found,
                resolution: row.resolution,
                resolved_at: row.resolved_at,
                resolved_by: row.resolved_by.map(|user_id| user_id.parse()).transpose()?,
            })
        })
        .transpose()
    }

    /// Delete the pair `key` from `pool`.
    async fn delete_in(pool: &SqlitePool, (project_id, matches_id): PairKey) -> Result<(), Error> {
        let project = project_id.to_string();
        let matches = matches_id.to_string();

        sqlx::query!(
            r#"DELETE FROM "possible_duplicates" WHERE "project_id" = ? AND "matches_id" = ?"#,
            project,
            matches,
        )
        .execute(pool)
        .await?;

        Ok(())
    }

    /// The pair `key`, if it's still to be decided
    /// (`undecided_possible_duplicates`).
    pub async fn undecided(key: PairKey) -> Result<Option<Self>, Error> {
        let pair = Self::read_in(db(), key).await?;
        let project = key.0.to_string();
        let matches = key.1.to_string();

        let undecided = sqlx::query_scalar!(
            r#"SELECT 1 AS "found!: i64" FROM "undecided_possible_duplicates"
               WHERE "project_id" = ? AND "matches_id" = ?"#,
            project,
            matches,
        )
        .fetch_optional(db())
        .await?
        .is_some();

        Ok(pair.filter(|_| undecided))
    }
}

impl LoadStorePeered for PossibleDuplicate {
    type DatabaseKey = PairKey;

    const GROUP: &str = "possible-duplicate";

    async fn save_to_database(&self) -> Result<(), Error> {
        self.save_in(db()).await
    }

    async fn read_from_database(key: PairKey) -> Result<Self, Error> {
        Self::read_in(db(), key)
            .await?
            .ok_or_else(|| anyhow!("No possible duplicate {} / {}", key.0, key.1))
    }

    async fn delete_from_database(key: PairKey) -> Result<(), Error> {
        Self::delete_in(db(), key).await
    }
}

/// Where pairs are kept: the database they're read from, and how one is
/// saved or deleted there. On a running instance that's its own database,
/// and every change goes to the peers too ([`Peered`]).
pub(crate) trait Pairs: Sync {
    fn pool(&self) -> &SqlitePool;

    fn put(&self, pair: &PossibleDuplicate) -> impl Future<Output = Result<(), Error>> + Send;

    fn remove(&self, key: PairKey) -> impl Future<Output = Result<(), Error>> + Send;
}

/// This instance's database, every change peered.
pub(crate) struct Peered;

impl Pairs for Peered {
    fn pool(&self) -> &SqlitePool {
        db()
    }

    async fn put(&self, pair: &PossibleDuplicate) -> Result<(), Error> {
        pair.store().await
    }

    async fn remove(&self, key: PairKey) -> Result<(), Error> {
        PossibleDuplicate::delete(key).await
    }
}

/// A project's name as it's compared: trimmed of spaces and in lower case,
/// as orrery's `name_key` makes it.
pub fn name_key(name: &str) -> String {
    name.trim_matches(' ').to_lowercase()
}

/// A website as it's compared: without its scheme, a leading "www." or
/// trailing slashes, in lower case; empty when it names no page past the
/// site itself. As orrery's `website_key` makes it.
pub fn website_key(url: &str) -> String {
    let key = url.trim().to_lowercase();
    let key = ["https://", "http://"]
        .into_iter()
        .find_map(|scheme| key.strip_prefix(scheme))
        .unwrap_or(&key);
    let key = key
        .strip_prefix("www.")
        .unwrap_or(key)
        .trim_end_matches('/');

    if key.contains('/') {
        key.to_string()
    } else {
        String::new()
    }
}

/// Whether a project of `status` is compared with a new one. Orrery compares
/// those whose status is one of its six (0 to 5), leaving out its legacy
/// codes (999 marked a project deleted before deletion existed); Expired is
/// hydra's name for a project orrery still calls active.
pub fn compared(status: ProjectStatus) -> bool {
    match status {
        ProjectStatus::Pending
        | ProjectStatus::Active
        | ProjectStatus::PeriodicallyActive
        | ProjectStatus::Hiatus
        | ProjectStatus::Complete
        | ProjectStatus::Hidden
        | ProjectStatus::Expired => true,
    }
}

/// One of the other projects a new one is compared with.
#[derive(Debug, Clone)]
pub struct Listed {
    pub project_id: Ulid,
    pub name: String,
    pub url: String,
    pub origin: String,
    pub status: ProjectStatus,
}

/// An origin as projects are compared by it: case aside, as orrery's
/// `iexact` has it, since "SciStarter" and "scistarter" both mark a project
/// added by hand.
fn origin_key(origin: &str) -> String {
    origin.to_uppercase()
}

/// A project a new one may be listed twice as.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Match {
    pub project_id: Ulid,
    pub same_name: bool,
    pub same_website: bool,
}

/// The projects among `others` that the project `project_id`, named `name`
/// with the website `url`, from `origin`, may be listed twice as, in the
/// order of `others`. Projects already marked duplicates or tests are left
/// out of `others` by the caller; those from another origin, those whose
/// status isn't [`compared`], and the project itself, are left out here.
pub fn matches(
    project_id: Ulid,
    name: &str,
    url: &str,
    origin: &str,
    others: impl IntoIterator<Item = Listed>,
) -> Vec<Match> {
    let name = name_key(name);
    let website = website_key(url);
    let origin = origin_key(origin);

    others
        .into_iter()
        .filter(|other| {
            other.project_id != project_id
                && origin_key(&other.origin) == origin
                && compared(other.status)
        })
        .filter_map(|other| {
            let same_name = !name.is_empty() && name_key(&other.name) == name;
            let same_website = !website.is_empty() && website_key(&other.url) == website;
            (same_name || same_website).then_some(Match {
                project_id: other.project_id,
                same_name,
                same_website,
            })
        })
        .collect()
}

/// Record each project the newly added `project_id` may duplicate, but
/// pairs already recorded either way round. Returns how many it recorded.
pub async fn note_possible_duplicates(project_id: Ulid) -> Result<usize, Error> {
    note_in(&Peered, project_id).await
}

pub(crate) async fn note_in(pairs: &impl Pairs, project_id: Ulid) -> Result<usize, Error> {
    let pool = pairs.pool();
    let id = project_id.to_string();

    let project = sqlx::query!(
        r#"SELECT name, url, origin FROM projects WHERE project_id = ?"#,
        id
    )
    .fetch_one(pool)
    .await?;

    // Earliest first, as orrery orders them.
    let others = sqlx::query!(
        r#"SELECT project_id, name, url, origin, status AS "status: ProjectStatus"
           FROM projects
           WHERE NOT duplicate AND NOT is_test
           ORDER BY unixepoch(created, 'subsec'), project_id"#
    )
    .fetch_all(pool)
    .await?
    .into_iter()
    .filter_map(|row| {
        Some(Listed {
            project_id: row.project_id.parse().ok()?,
            name: row.name,
            url: row.url,
            origin: row.origin,
            status: row.status,
        })
    });

    let mut recorded = 0;
    for found in matches(
        project_id,
        &project.name,
        &project.url,
        &project.origin,
        others,
    ) {
        let other = found.project_id.to_string();
        let known = sqlx::query_scalar!(
            r#"SELECT 1 AS "known!: i64" FROM "possible_duplicates"
               WHERE ("project_id" = ?1 AND "matches_id" = ?2)
                  OR ("project_id" = ?2 AND "matches_id" = ?1)"#,
            id,
            other,
        )
        .fetch_optional(pool)
        .await?
        .is_some();

        if !known {
            pairs
                .put(&PossibleDuplicate {
                    project_id,
                    matches_id: found.project_id,
                    orrery_id: None,
                    same_name: found.same_name,
                    same_website: found.same_website,
                    found: TimeString::now(),
                    resolution: Resolution::Undecided,
                    resolved_at: None,
                    resolved_by: None,
                })
                .await?;
            recorded += 1;
        }
    }

    Ok(recorded)
}

/// Settle `pair` as `staff` decided: not duplicates, or one of the two the
/// duplicate, which is then marked so and so no longer listed.
pub async fn resolve(
    pair: PossibleDuplicate,
    resolution: Resolution,
    staff: Ulid,
) -> Result<(), Error> {
    if let Some(duplicate) = pair.duplicate_under(resolution) {
        mark_duplicate_as_staff(duplicate, staff).await?;
    }

    PossibleDuplicate {
        resolution,
        resolved_at: Some(TimeString::now()),
        resolved_by: Some(staff),
        ..pair
    }
    .store()
    .await
}

/// Mark `project_id` a duplicate of another, on `staff`'s decision, as the
/// Duplicate box on its admin page does: a staff edit, logged as upkeep by
/// `staff`, which is not an update to the project. Orrery's
/// `Entity.mark_duplicate_as_staff`.
async fn mark_duplicate_as_staff(project_id: Ulid, staff: Ulid) -> Result<(), Error> {
    ProjectField::with_source(
        project_id,
        ProjectFieldValue::Duplicate(true),
        FieldSource::Staff,
    )
    .store()
    .await?;

    log_activity(
        None,
        Housekeeping::Project,
        staff,
        project_id,
        "Duplicate".to_string(),
    )
    .await
}

#[cfg(test)]
pub(crate) mod tests {
    use assert2::check;

    use super::*;
    use crate::search::fixtures::add_project;
    use crate::test_db::database;

    /// The test database's pairs, unpeered.
    pub(crate) struct Local(pub SqlitePool);

    impl Pairs for Local {
        fn pool(&self) -> &SqlitePool {
            &self.0
        }

        async fn put(&self, pair: &PossibleDuplicate) -> Result<(), Error> {
            pair.save_in(&self.0).await
        }

        async fn remove(&self, key: PairKey) -> Result<(), Error> {
            PossibleDuplicate::delete_in(&self.0, key).await
        }
    }

    /// Every pair in `pool`, by key.
    pub(crate) async fn all(pool: &SqlitePool) -> Vec<PossibleDuplicate> {
        let keys: Vec<(String, String)> = sqlx::query_as(
            r#"SELECT "project_id", "matches_id" FROM "possible_duplicates" ORDER BY 1, 2"#,
        )
        .fetch_all(pool)
        .await
        .unwrap();

        let mut pairs = Vec::new();
        for (project, matches) in keys {
            let key = (project.parse().unwrap(), matches.parse().unwrap());
            pairs.push(
                PossibleDuplicate::read_in(pool, key)
                    .await
                    .unwrap()
                    .unwrap(),
            );
        }
        pairs
    }

    fn listed(project_id: Ulid, name: &str, url: &str, status: ProjectStatus) -> Listed {
        Listed {
            project_id,
            name: name.to_string(),
            url: url.to_string(),
            origin: "CitSci".to_string(),
            status,
        }
    }

    #[test]
    fn a_name_is_compared_trimmed_of_spaces_and_in_lower_case() {
        check!(name_key("  Sea Search ") == "sea search");
        check!(name_key("ÉTUDE") == "étude");
        check!(
            name_key("\tTabbed") == "\ttabbed",
            "only spaces are trimmed"
        );
        check!(name_key("") == "");
    }

    #[test]
    fn a_website_is_compared_as_a_page_without_its_scheme_or_www() {
        check!(website_key("https://www.CitSci.org/projects/sea/") == "citsci.org/projects/sea");
        check!(website_key(" http://citsci.org/projects/sea//") == "citsci.org/projects/sea");
        check!(website_key("citsci.org/projects/sea") == "citsci.org/projects/sea");
        check!(website_key("ftp://citsci.org/x") == "ftp://citsci.org/x");
        check!(website_key("https://http://example.org") == "http://example.org");
    }

    #[test]
    fn a_bare_site_is_no_website_to_compare() {
        check!(website_key("https://www.inaturalist.org/") == "");
        check!(website_key("inaturalist.org") == "");
        check!(website_key("https://") == "");
        check!(website_key("") == "");
    }

    #[test]
    fn a_project_matches_others_by_name_or_by_page() {
        let new = Ulid::new();
        let (by_name, by_page, by_both, neither, site_only) = (
            Ulid::new(),
            Ulid::new(),
            Ulid::new(),
            Ulid::new(),
            Ulid::new(),
        );

        let found = matches(
            new,
            " Sea Search",
            "https://www.example.org/sea-search/",
            "CitSci",
            [
                listed(
                    by_name,
                    "SEA SEARCH",
                    "https://other.org/x",
                    ProjectStatus::Active,
                ),
                listed(
                    by_page,
                    "Something",
                    "http://example.org/sea-search",
                    ProjectStatus::Complete,
                ),
                listed(
                    by_both,
                    "sea search ",
                    "example.org/sea-search",
                    ProjectStatus::Hidden,
                ),
                listed(
                    neither,
                    "Sea Searching",
                    "https://example.org/",
                    ProjectStatus::Active,
                ),
                listed(
                    site_only,
                    "Other",
                    "https://www.example.org",
                    ProjectStatus::Active,
                ),
                listed(
                    new,
                    "Sea Search",
                    "https://www.example.org/sea-search/",
                    ProjectStatus::Active,
                ),
            ],
        );

        check!(
            found
                == vec![
                    Match {
                        project_id: by_name,
                        same_name: true,
                        same_website: false
                    },
                    Match {
                        project_id: by_page,
                        same_name: false,
                        same_website: true
                    },
                    Match {
                        project_id: by_both,
                        same_name: true,
                        same_website: true
                    },
                ]
        );
    }

    #[test]
    fn a_project_without_a_name_or_a_page_matches_nothing_by_it() {
        let found = matches(
            Ulid::new(),
            "  ",
            "https://example.org",
            "CitSci",
            [listed(
                Ulid::new(),
                "",
                "https://example.org",
                ProjectStatus::Active,
            )],
        );
        check!(found.is_empty());
    }

    /// One project listed by two partners is two listings; a project added
    /// by hand is one however its origin is spelled.
    #[test]
    fn only_projects_from_the_same_origin_case_aside_are_compared() {
        let (anecdata, by_hand) = (Ulid::new(), Ulid::new());
        let other_origin = |id, origin: &str| Listed {
            origin: origin.to_string(),
            ..listed(id, "Sea Search", "", ProjectStatus::Active)
        };

        let found = matches(
            Ulid::new(),
            "Sea Search",
            "",
            "SciStarter",
            [
                other_origin(anecdata, "Anecdata"),
                other_origin(by_hand, "scistarter"),
            ],
        );

        check!(
            found
                .iter()
                .map(|found| found.project_id)
                .collect::<Vec<_>>()
                == vec![by_hand]
        );
    }

    #[test]
    fn every_status_hydra_has_is_one_orrery_compares() {
        for status in ProjectStatus::ALL {
            check!(compared(status), "{status:?}");
        }
    }

    #[test]
    fn a_resolution_reads_as_orrery_spells_it() {
        check!("".parse::<Resolution>().unwrap() == Resolution::Undecided);
        check!("distinct".parse::<Resolution>().unwrap() == Resolution::Distinct);
        check!("project".parse::<Resolution>().unwrap() == Resolution::Project);
        check!("matches".parse::<Resolution>().unwrap() == Resolution::Matches);
        check!("Distinct".parse::<Resolution>().is_err());
    }

    #[test]
    fn choosing_a_side_names_the_duplicate() {
        let pair = PossibleDuplicate {
            project_id: Ulid::new(),
            matches_id: Ulid::new(),
            orrery_id: None,
            same_name: true,
            same_website: false,
            found: TimeString::now(),
            resolution: Resolution::Undecided,
            resolved_at: None,
            resolved_by: None,
        };
        check!(pair.duplicate_under(Resolution::Project) == Some(pair.project_id));
        check!(pair.duplicate_under(Resolution::Matches) == Some(pair.matches_id));
        check!(pair.duplicate_under(Resolution::Distinct) == None);
        check!(!pair.kept_by_orrery(), "found here, it's hydra's");
    }

    /// Add a project `id`, created `day` days into December 2026.
    async fn project(pool: &SqlitePool, id: Ulid, name: &str, url: &str, day: u32, set: &str) {
        let created = format!("created = '2026-12-{day:02}T12:00:00.5Z', url = '{url}'");
        let set = if set.is_empty() {
            created
        } else {
            format!("{created}, {set}")
        };
        add_project(pool, &id.to_string(), name, &set).await;
    }

    #[tokio::test]
    async fn a_new_project_is_paired_with_each_earlier_one_it_matches_once() {
        let pool = database(None).await;
        let pairs = Local(pool.clone());
        let (earliest, earlier, copy, test, new) = (
            Ulid::new(),
            Ulid::new(),
            Ulid::new(),
            Ulid::new(),
            Ulid::new(),
        );
        project(&pool, earlier, "Sea Search", "https://a.org/one", 2, "").await;
        project(
            &pool,
            earliest,
            "Other",
            "https://www.example.org/sea/",
            1,
            "",
        )
        .await;
        project(&pool, copy, "Sea Search", "", 3, "duplicate = 1").await;
        project(&pool, test, "Sea Search", "", 4, "is_test = 1").await;
        project(
            &pool,
            Ulid::new(),
            "Sea Search",
            "https://example.org/sea",
            4,
            "origin = 'Anecdata'",
        )
        .await;
        project(&pool, new, "sea search", "http://example.org/sea", 5, "").await;

        check!(note_in(&pairs, new).await.unwrap() == 2);

        let found = all(&pool).await;
        check!(found.len() == 2);
        let by_page = found
            .iter()
            .find(|pair| pair.matches_id == earliest)
            .unwrap();
        check!(by_page.project_id == new);
        check!((by_page.same_name, by_page.same_website) == (false, true));
        check!(by_page.resolution == Resolution::Undecided);
        check!(by_page.orrery_id == None);
        let by_name = found
            .iter()
            .find(|pair| pair.matches_id == earlier)
            .unwrap();
        check!((by_name.same_name, by_name.same_website) == (true, false));

        // Found again, the pairs aren't recorded twice; nor is one already
        // recorded the other way round.
        check!(note_in(&pairs, new).await.unwrap() == 0);
        check!(note_in(&pairs, earlier).await.unwrap() == 0);
        check!(all(&pool).await.len() == 2);
    }

    async fn undecided_projects(pool: &SqlitePool) -> Vec<String> {
        sqlx::query_scalar(
            r#"SELECT DISTINCT "project_id" FROM "undecided_possible_duplicates" ORDER BY 1"#,
        )
        .fetch_all(pool)
        .await
        .unwrap()
    }

    #[tokio::test]
    async fn a_pair_is_undecided_until_resolved_or_either_project_is_marked() {
        let pool = database(None).await;
        let pairs = Local(pool.clone());
        let (earlier, new) = (Ulid::new(), Ulid::new());
        project(&pool, earlier, "Sea Search", "", 1, "").await;
        project(&pool, new, "Sea Search", "", 2, "").await;
        note_in(&pairs, new).await.unwrap();
        let pair = all(&pool).await.remove(0);

        check!(undecided_projects(&pool).await == vec![new.to_string()]);

        for id in [earlier, new] {
            let mark = |duplicate: bool| {
                sqlx::query("UPDATE projects SET duplicate = ? WHERE project_id = ?")
                    .bind(duplicate)
                    .bind(id.to_string())
                    .execute(&pool)
            };
            mark(true).await.unwrap();
            check!(undecided_projects(&pool).await.is_empty(), "{id} marked");
            mark(false).await.unwrap();
        }

        pairs
            .put(&PossibleDuplicate {
                resolution: Resolution::Distinct,
                ..pair.clone()
            })
            .await
            .unwrap();
        check!(undecided_projects(&pool).await.is_empty());

        // A pair one of whose projects is gone is no question.
        pairs.put(&pair).await.unwrap();
        sqlx::query("DELETE FROM projects WHERE project_id = ?")
            .bind(earlier.to_string())
            .execute(&pool)
            .await
            .unwrap();
        check!(undecided_projects(&pool).await.is_empty());
    }
}
