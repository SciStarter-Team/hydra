use crate::middleware::analytics::{Device, Interaction};
use crate::middleware::authorization::Authenticated;
use crate::request_kind::{Hit, counted_redirect, refuse_prefetch};
use anyhow::Context;
use common::message::log::{ExternalLinkClickthroughRequest, ExternalLinkClickthroughResponse};
use common::request_kind::RequestKind;
use common::service::{log_clickthrough, request};
use poem::{
    IntoResponse, Response, handler,
    http::StatusCode,
    web::{Json, Path, RealIp},
};
use serde::Deserialize;
use std::net::IpAddr;
use tracing::error;
use ulid::Ulid;

/// Follow an external link, logging the hit.
///
/// A counted address like a go link: every hit is logged with its kind, a
/// prefetch is refused, and anything else is redirected.
#[handler]
pub async fn handle_external_link(
    Authenticated(user_info): Authenticated,
    RealIp(ip_address): RealIp,
    device: Device,
    interaction: Interaction,
    hit: Hit,
    Path(link_id): Path<Ulid>,
) -> Result<Response, poem::Error> {
    let kind = hit.kind();

    let ip_str = ip_address
        .unwrap_or_else(|| IpAddr::from([0, 0, 0, 0]))
        .to_string();

    let req_data = ExternalLinkClickthroughRequest {
        link_id,
        when: None, // Use current time
        ip_address: ip_str,
        device_id: device.into(),
        interaction_id: interaction.into(),
        user_id: user_info.as_ref().map(|u| u.user_id),
        link_type: "external_link".to_string(),
        program_id: None,
        geolocation: None, // Will be resolved from IP by log service
        request: hit.into(),
    };

    // Call log service to record clickthrough and get URL; an agent's
    // (crate::agent) is not recorded, so it only asks for the URL.
    let response: Result<ExternalLinkClickthroughResponse, _> = if common::agent::is_serving() {
        request("log.links.url", link_id).await
    } else {
        request("log.links.clickthrough", &req_data).await
    };
    let response = response
        .context("Failed to record external link clickthrough")
        .map_err(|e| {
            error!("External link clickthrough error: {}", e);
            poem::Error::from_string("Link not found", StatusCode::NOT_FOUND)
        })?;

    let Some(url) = response.url else {
        return Err(poem::Error::from_string(
            "Link not found",
            StatusCode::NOT_FOUND,
        ));
    };

    Ok(match kind {
        RequestKind::Prefetch => refuse_prefetch(),
        _ => counted_redirect(&url),
    })
}

/// Body of an outbound-link click beacon.
#[derive(Debug, Deserialize)]
pub struct ClickthroughBeacon {
    /// Absolute destination URL the user clicked.
    pub to_url: String,
    /// Path of the page the click originated from.
    pub from_path: String,
    /// Whether the link was a project page's Visit button, which counts as
    /// a visit to the project rather than any outbound click.
    #[serde(default)]
    pub visit: bool,
}

/// Record an outbound external-link click reported by `static/js/pagelife.js`.
///
/// Only a report one of the site's own pages sent is believed; anything else
/// posting here is answered the same way and recorded nowhere.
///
/// This replaces the old server-side href rewriting. Links stay direct; a
/// delegated `sendBeacon` handler posts here on external-link clicks. It records
/// the same `clickthroughs` data the `/-link` redirect path produces — IP,
/// geolocation, device, interaction and user are resolved server-side; only the
/// destination URL and originating path come from the client (the URL is
/// validated to be an absolute http(s) link).
#[handler]
pub async fn record_clickthrough(
    Authenticated(user_info): Authenticated,
    RealIp(ip_address): RealIp,
    device: Device,
    interaction: Interaction,
    hit: Hit,
    Json(beacon): Json<ClickthroughBeacon>,
) -> Result<impl IntoResponse, poem::Error> {
    if !(beacon.to_url.starts_with("http://") || beacon.to_url.starts_with("https://")) {
        return Ok(StatusCode::BAD_REQUEST);
    }

    if !hit.evidence().is_own_page_report() {
        return Ok(StatusCode::NO_CONTENT);
    }

    let ip_str = ip_address
        .unwrap_or_else(|| IpAddr::from([0, 0, 0, 0]))
        .to_string();

    if let Err(e) = log_clickthrough(
        None, // when - current time
        ip_str,
        String::from(device),
        String::from(interaction),
        user_info.as_ref().map(|u| u.user_id),
        beacon.from_path,
        beacon.to_url,
        if beacon.visit {
            common::message::project_stats::VISIT_LINK_TYPE
        } else {
            "external_link"
        },
        None, // program_id
        None, // geolocation - resolved from IP
        hit.into(),
    )
    .await
    {
        error!("Failed to record clickthrough beacon: {}", e);
    }

    Ok(StatusCode::NO_CONTENT)
}
