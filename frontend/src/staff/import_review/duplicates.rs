//! GET/POST `/staff/import-review/duplicates` — the projects that may be ones
//! SciStarter already lists, each with the projects it matches, for staff to
//! decide on: not duplicates, or which of the two is the duplicate. Ported
//! from orrery's `import_review.duplicates`.
//!
//! Until cutover orrery keeps the pairs it found ([`CopyKeeper`]): they're
//! shown here as orrery has them, and decided on orrery's page, whose
//! decision the sync then brings here. A pair found here is decided here.

use anyhow::Error;
use common::{primary::CopyKeeper, timestring::TimeString};
use jiff::{Timestamp, tz::TimeZone};
use poem::{
    IntoResponse, Response, handler,
    http::StatusCode,
    web::{Form, Redirect},
};
use sailfish::TemplateOnce;
use serde::Deserialize;
use ulid::Ulid;

use super::{admin_url, bad_request, html, project_url};
use crate::{
    middleware::{authorization::Authenticated, same_origin::SameOrigin},
    project::possible_duplicate::{PossibleDuplicate, Resolution, resolve},
};

/// This page.
pub const PAGE: &str = "/staff/import-review/duplicates";

/// Orrery's page, where the pairs it keeps are decided until cutover.
const ORRERY_PAGE: &str = "https://scistarter.org/staff/import-review/duplicates";

/// How many projects an undecided pair names as the later project.
pub async fn undecided_projects() -> Result<i64, Error> {
    Ok(sqlx::query_scalar!(
        r#"SELECT COUNT(DISTINCT project_id) AS "count!: i64" FROM undecided_possible_duplicates"#
    )
    .fetch_one(common::shared::db())
    .await?)
}

/// One of the two projects of a pair, as the page describes it.
struct Described {
    name: String,
    origin: String,
    added: String,
    status: String,
    published: bool,
    project_url: String,
    admin_url: String,
    url: String,
}

/// The date a project with the creation time `created` was added, as the
/// page gives it; blank if the time can't be read.
fn added_on(created: TimeString) -> String {
    Timestamp::try_from(created).map(added).unwrap_or_default()
}

/// The date a project was added, as the page gives it.
fn added(created: Timestamp) -> String {
    created
        .to_zoned(TimeZone::UTC)
        .strftime("%b %-d, %Y")
        .to_string()
}

/// One project the later project matches, and how it's decided.
struct PairRow {
    project_id: Ulid,
    matches_id: Ulid,
    other: Described,

    /// What the two have in common.
    why: &'static str,

    /// Whether orrery keeps the pair, and so decides it, until cutover.
    kept_by_orrery: bool,
}

/// A later project and every project it matches.
struct Group {
    project_id: Ulid,
    project: Described,
    pairs: Vec<PairRow>,
}

#[derive(TemplateOnce)]
#[template(path = "staff/import_review_duplicates.stpl.html")]
struct DuplicatesPage {
    groups: Vec<Group>,
    back_url: &'static str,
    orrery_page: &'static str,
}

/// What a pair's two projects have in common, as the page says it.
fn why(same_name: bool, same_website: bool) -> &'static str {
    match (same_name, same_website) {
        (true, true) => "name and web page",
        (true, false) => "name",
        (false, _) => "web page",
    }
}

/// GET `/staff/import-review/duplicates` — the undecided pairs, grouped by
/// the later project, the latest added first.
#[handler]
pub async fn page() -> Result<Response, Error> {
    let rows = sqlx::query!(
        r#"SELECT u.project_id, u.matches_id, u.orrery_id AS "orrery_id: i32",
                  u.same_name AS "same_name!: bool", u.same_website AS "same_website!: bool",
                  p.name AS p_name, p.origin AS p_origin, p.created AS "p_created: TimeString",
                  p.status AS p_status, p.url AS p_url, pe.slug AS "p_slug?",
                  COALESCE(pe.publish, 0) AS "p_published!: bool",
                  m.name AS m_name, m.origin AS m_origin, m.created AS "m_created: TimeString",
                  m.status AS m_status, m.url AS m_url, me.slug AS "m_slug?",
                  COALESCE(me.publish, 0) AS "m_published!: bool"
           FROM undecided_possible_duplicates u
           JOIN projects p ON p.project_id = u.project_id
           JOIN projects m ON m.project_id = u.matches_id
           LEFT JOIN entities pe ON pe.target = p.project_id AND pe.kind = 'Project'
           LEFT JOIN entities me ON me.target = m.project_id AND me.kind = 'Project'
           ORDER BY unixepoch(p.created, 'subsec') DESC, u.project_id,
                    unixepoch(m.created, 'subsec')"#
    )
    .fetch_all(common::shared::db())
    .await?;

    let mut groups: Vec<Group> = Vec::new();
    for row in rows {
        let project_id: Ulid = row.project_id.parse()?;
        let matches_id: Ulid = row.matches_id.parse()?;

        let pair = PairRow {
            project_id,
            matches_id,
            other: Described {
                name: row.m_name,
                origin: row.m_origin,
                added: added_on(row.m_created),
                status: row.m_status,
                published: row.m_published,
                project_url: project_url(&row.m_slug),
                admin_url: admin_url(matches_id),
                url: row.m_url,
            },
            why: why(row.same_name, row.same_website),
            kept_by_orrery: CopyKeeper::now().orrery_owns(row.orrery_id.map(i64::from)),
        };

        match groups.last_mut() {
            Some(group) if group.project_id == project_id => group.pairs.push(pair),
            _ => groups.push(Group {
                project_id,
                project: Described {
                    name: row.p_name,
                    origin: row.p_origin,
                    added: added_on(row.p_created),
                    status: row.p_status,
                    published: row.p_published,
                    project_url: project_url(&row.p_slug),
                    admin_url: admin_url(project_id),
                    url: row.p_url,
                },
                pairs: vec![pair],
            }),
        }
    }

    Ok(html(
        DuplicatesPage {
            groups,
            back_url: "/staff/import-review",
            orrery_page: ORRERY_PAGE,
        }
        .render_once()?,
    ))
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct DecideForm {
    project: String,
    matches: String,
    resolution: String,
}

/// POST `/staff/import-review/duplicates` — settle one undecided pair as the
/// reviewer chose, then show the page again.
#[handler]
pub async fn decide(
    _same_origin: SameOrigin,
    Form(form): Form<DecideForm>,
    Authenticated(user_info): Authenticated,
) -> Result<Response, Error> {
    let user_info = user_info.ok_or_else(|| anyhow::anyhow!("Authentication required"))?;

    let (Ok(project_id), Ok(matches_id)) = (
        Ulid::from_string(&form.project),
        Ulid::from_string(&form.matches),
    ) else {
        return Ok(bad_request("project and matches must be project ids"));
    };

    let Some(resolution) = form
        .resolution
        .parse::<Resolution>()
        .ok()
        .filter(|resolution| *resolution != Resolution::Undecided)
    else {
        return Ok(bad_request("resolution must be one of the choices"));
    };

    let Some(pair) = PossibleDuplicate::undecided((project_id, matches_id)).await? else {
        return Ok(Response::builder()
            .status(StatusCode::NOT_FOUND)
            .content_type("text/plain; charset=utf-8")
            .body("There is no such pair still to decide."));
    };

    if pair.kept_by_orrery() {
        return Ok(Response::builder()
            .status(StatusCode::CONFLICT)
            .content_type("text/plain; charset=utf-8")
            .body(format!(
                "Orrery keeps this pair until cutover; decide it at {ORRERY_PAGE}"
            )));
    }

    resolve(pair, resolution, user_info.user_id).await?;

    tracing::info!(
        %project_id,
        %matches_id,
        resolution = resolution.as_str(),
        reviewer = %user_info.user_id,
        "Decided a possible duplicate"
    );

    Ok(Redirect::see_other(PAGE).into_response())
}

#[cfg(test)]
mod tests {
    use assert2::check;

    use super::*;

    fn described(name: &str) -> Described {
        Described {
            name: name.to_string(),
            origin: String::new(),
            added: "Dec 10, 2026".to_string(),
            status: "Active".to_string(),
            published: false,
            project_url: "/projects/sea-search".to_string(),
            admin_url: "/-admin/projects/01JKXMG6RD1WASJ3YTYE7QM9KM".to_string(),
            url: "https://example.org/sea".to_string(),
        }
    }

    fn page_with(kept_by_orrery: bool) -> String {
        let project_id: Ulid = "01JKXMG6RD1WASJ3YTYE7QM9KM".parse().unwrap();
        let matches_id: Ulid = "01JKXMG6T0JYGZQGF729A8MHCE".parse().unwrap();
        DuplicatesPage {
            groups: vec![Group {
                project_id,
                project: described("Sea Search"),
                pairs: vec![PairRow {
                    project_id,
                    matches_id,
                    other: Described {
                        added: "Mar 3, 2019".to_string(),
                        origin: "CitSci.org".to_string(),
                        published: true,
                        ..described("Sea search")
                    },
                    why: why(true, true),
                    kept_by_orrery,
                }],
            }],
            back_url: "/staff/import-review",
            orrery_page: ORRERY_PAGE,
        }
        .render_once()
        .unwrap()
    }

    #[test]
    fn a_pair_says_what_the_two_have_in_common() {
        check!(why(true, true) == "name and web page");
        check!(why(true, false) == "name");
        check!(why(false, true) == "web page");
    }

    #[test]
    fn a_pair_found_here_is_decided_here() {
        let html = page_with(false);

        check!(html.contains("<h2>Sea Search</h2>"));
        check!(html.contains("No origin &middot;"));
        check!(html.contains("CitSci.org &middot;"));
        check!(html.contains("Same name and web page as:"));
        check!(html.contains(
            r#"<input type="hidden" name="project" value="01JKXMG6RD1WASJ3YTYE7QM9KM">"#
        ));
        check!(html.contains(
            r#"<input type="hidden" name="matches" value="01JKXMG6T0JYGZQGF729A8MHCE">"#
        ));
        check!(html.contains(r#"value="distinct">Not duplicates</button>"#));
        check!(
            html.contains(
                r#"value="project">The one added Dec 10, 2026 is the duplicate</button>"#
            )
        );
        check!(
            html.contains(r#"value="matches">The one added Mar 3, 2019 is the duplicate</button>"#)
        );
        check!(!html.contains(ORRERY_PAGE));
    }

    #[test]
    fn a_pair_orrery_keeps_is_decided_there() {
        let html = page_with(true);

        check!(html.contains("Same name and web page as:"));
        check!(!html.contains("<form"));
        check!(html.contains(ORRERY_PAGE));
    }

    #[test]
    fn nothing_to_decide_says_so() {
        let html = DuplicatesPage {
            groups: Vec::new(),
            back_url: "/staff/import-review",
            orrery_page: ORRERY_PAGE,
        }
        .render_once()
        .unwrap();

        check!(html.contains("Nothing to decide."));
    }

    #[test]
    fn a_date_is_given_as_the_page_gives_it() {
        check!(added("2026-12-10T23:59:59Z".parse().unwrap()) == "Dec 10, 2026");
        check!(added("2019-03-03T00:00:00Z".parse().unwrap()) == "Mar 3, 2019");
    }
}
