//! GET `/ssa-progress` and `/ssa-progress.csv` — how far NASA's Solar System
//! Ambassadors have got through SciStarter's trainings, as of any day, open
//! to staff and to the program's coordinators at NASA — and
//! `/ssa-progress/roster`, where staff load NASA's rosters, and
//! `/ssa-progress/zoom`, where they import Zoom's webinars. The same pages as
//! orrery's.
//!
//! Who counts, who may look, the chart, the roster upload and the pages are
//! shared with orrery byte-for-byte (see `common::ssa_progress`); the user
//! service keeps the rosters and reads each matching account's milestones
//! (`user.ssa.history`), along with its copy of the Zoom account's webinars,
//! which the Do NASA Science LIVE figures count (`user.ssa.webinars`), and
//! the log service counts what those accounts contributed to affiliate
//! projects, by day (`log.participation_by_users`). This file only works out
//! who is asking, names the projects, serves the pages and the CSV, and asks
//! the user service to keep a confirmed roster or import from Zoom
//! (`user.ssa.zoom_import`).
//!
//! **Contributions**, as orrery counts them: participation in a project
//! marked affiliate, one record per repetition, dated by the day in UTC.
//! Reports of joining a project are left out, and so is the Foundations
//! training module, which records a contribution when it is finished and is
//! counted among the milestones instead.
//!
//! Until cutover staff load rosters and import from Zoom in orrery, and hydra
//! copies what they load and import, so the upload pages and the import answer
//! 404 here, the way a page hydra does not serve would.

use std::{collections::HashMap, sync::Arc, time::Duration};

use common::{
    message::{
        dashboard::{
            SsaAccount, SsaHistoryResponse, SsaRosterLoad, SsaWebinar, SsaWebinarsPage,
            SsaWebinarsRequest, SsaZoomImported,
        },
        log::{ParticipationByUsersRequest, ParticipationByUsersResponse},
        user::{BasicInfo, UserEmailInfo, UserEmailInfoRequest},
    },
    primary::CopyKeeper,
    report_kit::day::Day,
    service::{request, request_timeout},
    shared::db,
    ssa_progress::{
        page,
        report::{self, Contribution, History, Project},
        upload,
    },
};
use jiff::{Timestamp, tz::TimeZone};
use poem::{
    IntoResponse, Response, handler,
    http::{StatusCode, header},
    web::{Form, Multipart, Query, Redirect},
};
use serde::Deserialize;
use ulid::Ulid;

use crate::{
    keepalive,
    middleware::authorization::Authenticated,
    staff::report_range::{RangeQuery, generated, moment},
};

/// Whether staff load rosters and import from Zoom here: only once hydra
/// keeps the copies. Until then orrery is where they are loaded and
/// imported, and the copies here are refreshed from its.
fn managed_here() -> bool {
    !CopyKeeper::now().orrery_keeps_copies()
}

/// How long the import from Zoom is waited for. It reads every webinar on
/// the account, which takes a minute or two, and longer while Zoom asks it
/// to slow down.
const IMPORT_WAIT: Duration = Duration::from_secs(15 * 60);

/// The Foundations training module, an affiliate project in the records but
/// a training here, whose completion the milestones count.
const FOUNDATIONS_SLUG: &str = "foundations-of-citizen-science-training-module";

/// Room for NASA's workbook, a few thousand rows of a few columns.
pub const UPLOAD_LIMIT: usize = 16 * 1024 * 1024;

/// Today, in UTC, the day the report's days are counted in.
fn today() -> Day {
    let today = Timestamp::now().to_zoned(TimeZone::UTC).date();
    Day::new(
        i32::from(today.year()),
        today.month() as u32,
        today.day() as u32,
    )
    .expect("jiff dates are real days")
}

#[derive(Debug, Default, Deserialize)]
pub struct AsOfQuery {
    as_of: Option<String>,
}

/// GET `/ssa-progress` — the page.
#[handler]
#[tracing::instrument]
pub async fn index(
    Authenticated(user): Authenticated,
    Query(as_of): Query<AsOfQuery>,
    Query(range): Query<RangeQuery>,
) -> Result<Response, anyhow::Error> {
    let user = match reader(user, page::URL).await? {
        Ok(user) => user,
        Err(response) => return Ok(response),
    };

    let (history, zoom_imported) = fetch_history().await?;
    let today = today();
    let generated = generated();
    let zoom_imported = zoom_imported.as_deref().and_then(imported_moment);

    Ok(Response::builder()
        .content_type("text/html; charset=utf-8")
        .body(page::render(&page::View {
            history: &history,
            as_of: page::as_of(as_of.as_of.as_deref(), today),
            range: range.range(
                Timestamp::now().to_zoned(TimeZone::UTC).date(),
                page::DEFAULT_SPAN,
            ),
            today,
            generated: &generated,
            may_manage: may_manage(&user),
            zoom_imported: zoom_imported.as_deref(),
            may_import: may_manage(&user),
        })))
}

/// GET `/ssa-progress.csv` — one row per SSA with an account, as of a day.
#[handler]
#[tracing::instrument]
pub async fn csv(
    Authenticated(user): Authenticated,
    Query(query): Query<AsOfQuery>,
) -> Result<Response, anyhow::Error> {
    if let Err(response) = reader(user, page::CSV_URL).await? {
        return Ok(response);
    }

    let (history, _) = fetch_history().await?;
    let as_of = page::as_of(query.as_of.as_deref(), today());

    Ok(Response::builder()
        .content_type("text/csv")
        .header(
            header::CONTENT_DISPOSITION,
            format!(r#"attachment; filename="{}""#, page::csv_filename(as_of)),
        )
        .body(history.as_of(as_of).csv()?))
}

/// GET `/staff/solar-system-ambassadors` — where the staff CSV this page
/// replaced used to be, sent on to the page's CSV.
#[handler]
pub fn legacy_staff_csv() -> Redirect {
    Redirect::permanent(page::CSV_URL)
}

/// The rosters, and the accounts on them, as the user service keeps them.
async fn fetch_stored() -> Result<SsaHistoryResponse, anyhow::Error> {
    request("user.ssa.history", ()).await
}

/// Every roster, and every SSA's milestones, contributions and DNSLs, and
/// when the Zoom account the DNSLs come from was last imported.
async fn fetch_history() -> Result<(History, Option<String>), anyhow::Error> {
    let (stored, (webinars, imported)) = tokio::try_join!(fetch_stored(), fetch_webinars())?;
    let contributions = fetch_contributions(&stored.accounts).await?;
    Ok((stored.history(&contributions, &webinars)?, imported))
}

/// How many times a read of the webinars starts again because the copy
/// changed under it, before giving up. A change is a sync from orrery, at
/// most hourly, so a second read almost always finds it settled.
const WEBINAR_READS: usize = 3;

/// The DNSL webinars the user service keeps, read page by page
/// (`user.ssa.webinars`), and when they were last imported. Pages of one
/// version of the copy only: should it change partway, the read starts
/// again.
async fn fetch_webinars() -> Result<(Vec<SsaWebinar>, Option<String>), anyhow::Error> {
    'read: for _ in 0..WEBINAR_READS {
        let mut parts = Vec::new();
        let mut first: Option<SsaWebinarsPage> = None;
        let mut start = Some(0);
        while let Some(at) = start {
            let mut page: SsaWebinarsPage =
                request("user.ssa.webinars", SsaWebinarsRequest { start: at }).await?;
            if first
                .as_ref()
                .is_some_and(|first| first.version != page.version)
            {
                continue 'read;
            }
            parts.append(&mut page.parts);
            start = page.next;
            first.get_or_insert(page);
        }
        let imported = first.and_then(|first| first.zoom_imported);
        return Ok((SsaWebinar::assemble(parts)?, imported));
    }
    Err(anyhow::anyhow!(
        "the Zoom webinars changed under each of {WEBINAR_READS} reads"
    ))
}

/// When the Zoom account was last imported (`imported`), as the page says
/// it; an unreadable time is left out, with word of it, rather than costing
/// the page.
fn imported_moment(imported: &str) -> Option<String> {
    match imported.parse::<Timestamp>() {
        Ok(at) => Some(moment(at)),
        Err(err) => {
            tracing::warn!(imported, %err, "the Zoom import's time can't be read");
            None
        }
    }
}

/// What each of `accounts` contributed to affiliate projects, a
/// [`Contribution`] per project and day, by account.
async fn fetch_contributions(
    accounts: &[SsaAccount],
) -> Result<HashMap<Ulid, Vec<Contribution>>, anyhow::Error> {
    let projects: HashMap<String, Project> = sqlx::query!(
        r#"SELECT p.project_id AS "project_id!", p.name, e.slug AS "slug!"
           FROM projects p
           JOIN entities e ON e.kind = 'Project' AND e.target = p.project_id
           WHERE p.is_affiliate = 1 AND e.slug <> ?"#,
        FOUNDATIONS_SLUG
    )
    .fetch_all(db())
    .await?
    .into_iter()
    .map(|row| {
        (
            row.project_id,
            Project {
                path: crate::project::detail::path(&row.slug),
                name: row.name,
            },
        )
    })
    .collect();

    let mut user_ids: Vec<String> = accounts
        .iter()
        .map(|account| account.user_id.to_string())
        .collect();
    user_ids.sort();
    user_ids.dedup();

    let counted: ParticipationByUsersResponse = request(
        "log.participation_by_users",
        ParticipationByUsersRequest {
            user_ids,
            project_ids: projects.keys().cloned().collect(),
            by_day: true,
            contributions_only: true,
        },
    )
    .await?;

    let mut contributions: HashMap<Ulid, Vec<Contribution>> = HashMap::new();
    for entry in counted.entries {
        let Some(project) = projects.get(&entry.project_id) else {
            continue;
        };
        // A record dated beyond reading is left out, with word of it, rather
        // than costing the whole report.
        let Some(day) = entry.day.as_deref().and_then(Day::parse) else {
            tracing::warn!(?entry, "an SSA contribution's day can't be read");
            continue;
        };
        contributions
            .entry(entry.user_id.parse()?)
            .or_default()
            .push(Contribution {
                project: project.clone(),
                day,
                count: u64::try_from(entry.count)?,
            });
    }

    Ok(contributions)
}

/// Whether `user`, who may see the report, may also load a roster and
/// import from Zoom here.
fn may_manage(user: &BasicInfo) -> bool {
    managed_here() && report::may_manage(user.is_staff)
}

/// The reader, once they may see the report; otherwise what to answer
/// instead: the sign-in page for a visitor, a refusal for an account that is
/// neither staff nor a partner.
async fn reader(
    user: Option<Arc<BasicInfo>>,
    url: &str,
) -> Result<Result<Arc<BasicInfo>, Response>, anyhow::Error> {
    let Some(user) = user else {
        return Ok(Err(Redirect::see_other(format!(
            "/login?next={}",
            urlencoding::encode(url)
        ))
        .into_response()));
    };

    let sign_in_address = if user.is_staff {
        String::new()
    } else {
        sign_in_address(&user).await?
    };

    if report::may_view(user.is_staff, &sign_in_address) {
        Ok(Ok(user))
    } else {
        Ok(Err((
            StatusCode::FORBIDDEN,
            "This page is open to SciStarter staff and the Solar System Ambassadors program's coordinators, and your account is not among them.",
        )
            .into_response()))
    }
}

/// The reader, once they may load a roster here; otherwise what to answer
/// instead.
async fn uploader(
    user: Option<Arc<BasicInfo>>,
) -> Result<Result<Arc<BasicInfo>, Response>, anyhow::Error> {
    manager(
        user,
        upload::URL,
        "Rosters are loaded by SciStarter staff. Please send NASA's roster to SciStarter.",
    )
    .await
}

/// The reader, once they may manage the report here, from `url`; otherwise
/// what to answer instead, `refusal` for a reader who may only look.
async fn manager(
    user: Option<Arc<BasicInfo>>,
    url: &str,
    refusal: &'static str,
) -> Result<Result<Arc<BasicInfo>, Response>, anyhow::Error> {
    if !managed_here() {
        return Ok(Err(StatusCode::NOT_FOUND.into_response()));
    }

    let user = match reader(user, url).await? {
        Ok(user) => user,
        Err(response) => return Ok(Err(response)),
    };

    if may_manage(&user) {
        Ok(Ok(user))
    } else {
        Ok(Err((StatusCode::FORBIDDEN, refusal).into_response()))
    }
}

/// The address `user` signs in with, for [`report::may_view`]: their primary
/// address, and only once it is verified. Access is granted by address, so an
/// account that has not shown it holds its address gets none.
async fn sign_in_address(user: &BasicInfo) -> Result<String, anyhow::Error> {
    let info: UserEmailInfo = request(
        "user.info.email_info",
        UserEmailInfoRequest {
            user_id: user.user_id,
        },
    )
    .await?;

    Ok(if info.verified {
        info.primary_email
    } else {
        String::new()
    })
}

/// The upload form, with any notice or problem.
async fn form_page(
    status: StatusCode,
    notice: Option<&str>,
    problem: Option<&str>,
) -> Result<Response, anyhow::Error> {
    let loaded = fetch_stored().await?.loaded()?;

    Ok(Response::builder()
        .status(status)
        .content_type("text/html; charset=utf-8")
        .body(upload::form(&loaded, today(), notice, problem)))
}

#[derive(Debug, Default, Deserialize)]
pub struct LoadedQuery {
    /// The date of a roster just loaded.
    loaded: Option<String>,
}

/// GET `/ssa-progress/roster` — the upload form, saying which roster was
/// just loaded, if one was.
#[handler]
#[tracing::instrument]
pub async fn roster_form(
    Authenticated(user): Authenticated,
    Query(query): Query<LoadedQuery>,
) -> Result<Response, anyhow::Error> {
    if let Err(response) = uploader(user).await? {
        return Ok(response);
    }

    // The notice is built from the stored roster, not from the query, so a
    // crafted link can say only what is true.
    let (history, _) = fetch_history().await?;
    let notice = query
        .loaded
        .as_deref()
        .and_then(Day::parse)
        .and_then(|day| {
            history
                .rosters()
                .iter()
                .rev()
                .find(|roster| roster.as_of == day)
        })
        .map(|roster| upload::loaded_notice(roster.as_of, roster.addresses.len()));

    form_page(StatusCode::OK, notice.as_deref(), None).await
}

/// The upload form's fields, or a message for staff when the upload did not
/// arrive whole.
async fn read_submission(mut multipart: Multipart) -> Result<upload::Submission, String> {
    let incomplete = |err| format!("The upload did not arrive complete ({err}). Please try again.");
    let mut submission = upload::Submission::default();

    while let Some(field) = multipart.next_field().await.map_err(incomplete)? {
        let name = field.name().unwrap_or_default().to_owned();
        let filename = field.file_name().unwrap_or_default().to_owned();
        let bytes = field.bytes().await.map_err(incomplete)?;

        match name.as_str() {
            "as_of" => submission.as_of = String::from_utf8_lossy(&bytes).into_owned(),
            // A file input left empty still sends a part, with no name and
            // no content.
            "roster" if !bytes.is_empty() => {
                submission.filename = filename;
                submission.bytes = bytes;
            }
            "pasted" => submission.pasted = String::from_utf8_lossy(&bytes).into_owned(),
            _ => {}
        }
    }

    Ok(submission)
}

/// POST `/ssa-progress/roster/preview` — what the roster sent would change,
/// for staff to confirm. Input staff can correct re-renders the form with a
/// message and a 400.
#[handler]
#[tracing::instrument(skip(multipart))]
pub async fn roster_preview(
    Authenticated(user): Authenticated,
    multipart: Multipart,
) -> Result<Response, anyhow::Error> {
    if let Err(response) = uploader(user).await? {
        return Ok(response);
    }

    let candidate = match read_submission(multipart)
        .await
        .and_then(|submission| submission.read(today()))
    {
        Ok(candidate) => candidate,
        Err(problem) => return form_page(StatusCode::BAD_REQUEST, None, Some(&problem)).await,
    };

    let (history, _) = fetch_history().await?;

    Ok(Response::builder()
        .content_type("text/html; charset=utf-8")
        .body(upload::preview(&history, &candidate)))
}

#[derive(Debug, Deserialize)]
pub struct ConfirmForm {
    as_of: String,
    source: String,
    addresses: String,
}

/// POST `/ssa-progress/roster` — keep a confirmed roster, then show the form
/// again saying so.
#[handler]
#[tracing::instrument(skip(form))]
pub async fn roster_load(
    Authenticated(user): Authenticated,
    Form(form): Form<ConfirmForm>,
) -> Result<Response, anyhow::Error> {
    let user = match uploader(user).await? {
        Ok(user) => user,
        Err(response) => return Ok(response),
    };

    let confirmed =
        match upload::Confirmed::read(&form.as_of, &form.source, &form.addresses, today()) {
            Ok(confirmed) => confirmed,
            Err(problem) => return form_page(StatusCode::BAD_REQUEST, None, Some(&problem)).await,
        };

    let size = confirmed.addresses.len();

    let () = request(
        "user.ssa.load_roster",
        SsaRosterLoad {
            as_of: confirmed.as_of.to_string(),
            source: confirmed.source,
            addresses: confirmed.addresses.into_iter().collect(),
            uploaded_by: user.user_id,
        },
    )
    .await?;

    tracing::info!(
        uploader = %user.user_id,
        as_of = %confirmed.as_of,
        size,
        "loaded a Solar System Ambassadors roster"
    );

    Ok(Redirect::see_other(format!("{}?loaded={}", upload::URL, confirmed.as_of)).into_response())
}

/// POST `/ssa-progress/zoom` — import the Zoom account's webinars, for
/// staff. The import takes a minute or two, so the answer is kept alive
/// until it is done, and is a page that says how it went, which the
/// report's script reads without leaving the report.
#[handler]
#[tracing::instrument]
pub async fn zoom_import(Authenticated(user): Authenticated) -> Result<Response, anyhow::Error> {
    let user = match manager(user, page::URL, "SciStarter staff import from Zoom.").await? {
        Ok(user) => user,
        Err(response) => return Ok(response),
    };

    Ok(keepalive::html(async move {
        let imported: Result<SsaZoomImported, _> =
            request_timeout("user.ssa.zoom_import", (), IMPORT_WAIT).await;

        match imported {
            Ok(imported) => {
                tracing::info!(importer = %user.user_id, summary = imported.summary, "imported from Zoom");
                page::import_outcome(true, &imported.summary)
            }
            Err(err) => {
                tracing::error!(importer = %user.user_id, "the import from Zoom failed: {err:#}");
                page::import_outcome(
                    false,
                    &format!("The import from Zoom failed, and nothing was changed. {err}"),
                )
            }
        }
    }))
}
