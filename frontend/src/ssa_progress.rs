//! GET `/ssa-progress` and `/ssa-progress.csv` — how far NASA's Solar System
//! Ambassadors have got through SciStarter's trainings, as of any day, open
//! to staff and to the program's coordinators at NASA — and
//! `/ssa-progress/roster`, where staff load NASA's rosters. The same pages as
//! orrery's.
//!
//! Who counts, who may look, the chart, the roster upload and the pages are
//! shared with orrery byte-for-byte (see `common::ssa_progress`); the user
//! service keeps the rosters and reads each matching account's milestones
//! (`user.ssa.history`). This file only works out who is asking, serves the
//! pages and the CSV, and hands a confirmed roster to the user service.
//!
//! Until cutover staff load rosters in orrery and hydra copies them, so the
//! upload pages answer 404 here, the way a page hydra does not serve would.

use std::sync::Arc;

use common::{
    message::{
        dashboard::{SsaHistoryResponse, SsaRosterLoad},
        user::{BasicInfo, UserEmailInfo, UserEmailInfoRequest},
    },
    primary::CopyKeeper,
    report_kit::day::Day,
    service::request,
    ssa_progress::{page, report, upload},
};
use jiff::{Timestamp, tz::TimeZone};
use poem::{
    IntoResponse, Response, handler,
    http::{StatusCode, header},
    web::{Form, Multipart, Query, Redirect},
};
use serde::Deserialize;

use crate::{
    middleware::authorization::Authenticated,
    staff::report_range::{RangeQuery, generated},
};

/// Whether staff load rosters here: only once hydra keeps the roster. Until
/// then orrery is where they are loaded, and the copy here is refreshed from
/// it.
const UPLOADS_HERE: bool = !CopyKeeper::NOW.orrery_keeps_copies();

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

    let history = fetch_history().await?.history()?;
    let today = today();
    let generated = generated();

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
            may_upload: may_upload(&user),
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

    let history = fetch_history().await?.history()?;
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

async fn fetch_history() -> Result<SsaHistoryResponse, anyhow::Error> {
    request("user.ssa.history", ()).await
}

/// Whether `user`, who may see the report, may also load a roster here.
fn may_upload(user: &BasicInfo) -> bool {
    UPLOADS_HERE && report::may_upload(user.is_staff)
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
    if !UPLOADS_HERE {
        return Ok(Err(StatusCode::NOT_FOUND.into_response()));
    }

    let user = match reader(user, upload::URL).await? {
        Ok(user) => user,
        Err(response) => return Ok(Err(response)),
    };

    if may_upload(&user) {
        Ok(Ok(user))
    } else {
        Ok(Err((
            StatusCode::FORBIDDEN,
            "Rosters are loaded by SciStarter staff. Please send NASA's roster to SciStarter.",
        )
            .into_response()))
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
    let loaded = fetch_history().await?.loaded()?;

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
    let history = fetch_history().await?.history()?;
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

    let history = fetch_history().await?.history()?;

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
