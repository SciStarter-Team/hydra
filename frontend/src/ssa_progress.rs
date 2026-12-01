//! GET `/ssa-progress` and `/ssa-progress.csv` — how far NASA's Solar System
//! Ambassadors have got through SciStarter's trainings, open to staff and to
//! the program's coordinators at NASA. The same page as orrery's.
//!
//! Who counts, who may look, and the page itself are shared with orrery
//! byte-for-byte (see `common::ssa_progress`); the user service reads the
//! roster and each matching account's milestones (`user.ssa.progress`). This
//! file only works out who is asking and serves the page and the CSV.

use std::sync::Arc;

use common::{
    message::{
        dashboard::SsaProgressResponse,
        user::{BasicInfo, UserEmailInfo, UserEmailInfoRequest},
    },
    service::request,
    ssa_progress::{page, report},
};
use poem::{
    IntoResponse, Response, handler,
    http::{StatusCode, header},
    web::Redirect,
};

use crate::{middleware::authorization::Authenticated, staff::report_range::generated};

/// GET `/ssa-progress` — the page.
#[handler]
#[tracing::instrument]
pub async fn index(Authenticated(user): Authenticated) -> Result<Response, anyhow::Error> {
    if let Some(response) = refusal(user, page::URL).await? {
        return Ok(response);
    }

    let progress = fetch_progress().await?;

    Ok(Response::builder()
        .content_type("text/html; charset=utf-8")
        .body(page::render(&progress, &generated())))
}

/// GET `/ssa-progress.csv` — one row per Ambassador with an account.
#[handler]
#[tracing::instrument]
pub async fn csv(Authenticated(user): Authenticated) -> Result<Response, anyhow::Error> {
    if let Some(response) = refusal(user, page::CSV_URL).await? {
        return Ok(response);
    }

    let progress = fetch_progress().await?;

    Ok(Response::builder()
        .content_type("text/csv")
        .header(
            header::CONTENT_DISPOSITION,
            format!(r#"attachment; filename="{}""#, page::CSV_FILENAME),
        )
        .body(progress.csv()?))
}

/// GET `/staff/solar-system-ambassadors` — where the staff CSV this page
/// replaced used to be, sent on to the page's CSV.
#[handler]
pub fn legacy_staff_csv() -> Redirect {
    Redirect::permanent(page::CSV_URL)
}

async fn fetch_progress() -> Result<report::Progress, anyhow::Error> {
    let response: SsaProgressResponse = request("user.ssa.progress", ()).await?;
    Ok(response.progress())
}

/// What to answer instead of the report when the request may not see it:
/// the sign-in page for a visitor, a refusal for an account that is neither
/// staff nor a partner. `None` when it may.
async fn refusal(
    user: Option<Arc<BasicInfo>>,
    url: &str,
) -> Result<Option<Response>, anyhow::Error> {
    let Some(user) = user else {
        return Ok(Some(
            Redirect::see_other(format!("/login?next={}", urlencoding::encode(url)))
                .into_response(),
        ));
    };

    let sign_in_address = if user.is_staff {
        String::new()
    } else {
        sign_in_address(&user).await?
    };

    if report::may_view(user.is_staff, &sign_in_address) {
        Ok(None)
    } else {
        Ok(Some(
            (
                StatusCode::FORBIDDEN,
                "This page is open to SciStarter staff and the Solar System Ambassadors program's coordinators, and your account is not among them.",
            )
                .into_response(),
        ))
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
