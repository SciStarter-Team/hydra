//! Checking the bearer token a request to a protected resource carries.

use poem::{IntoResponse, Response, http::HeaderMap, http::StatusCode, web::Json};
use serde_json::json;

use super::resource::ProtectedResource;
use super::scope::{self, Scope};
use super::types::AccessToken;
use crate::peering::LoadStorePeered;

/// Why a request's token does not let it in.
#[derive(Debug, PartialEq, Eq)]
pub enum Refusal {
    /// It carried no token.
    Missing,
    /// It carried a token that is unknown, expired, or for another resource.
    Invalid,
    /// Its token is good here but was not granted `Scope`.
    Insufficient(Scope),
}

impl Refusal {
    /// The response refusing a request to `resource`, which tells the
    /// client where to get a token for it (RFC 9728 §5.1).
    pub fn response(&self, resource: &ProtectedResource) -> Response {
        let (status, error, description) = match self {
            Refusal::Missing => (StatusCode::UNAUTHORIZED, None, "sign-in required"),
            Refusal::Invalid => (
                StatusCode::UNAUTHORIZED,
                Some("invalid_token"),
                "the access token is invalid or has expired",
            ),
            Refusal::Insufficient(_) => (
                StatusCode::FORBIDDEN,
                Some("insufficient_scope"),
                "the access token does not grant this",
            ),
        };

        (
            status,
            Json(json!({
                "error": error.unwrap_or("unauthorized"),
                "error_description": description,
            })),
        )
            .with_header("WWW-Authenticate", resource.challenge(error))
            .into_response()
    }
}

/// The token in an `Authorization: Bearer` header, if there is one.
pub fn presented(headers: &HeaderMap) -> Option<&str> {
    headers
        .get("authorization")
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.strip_prefix("Bearer "))
        .map(str::trim)
        .filter(|token| !token.is_empty())
}

/// The token a request to `resource` carries, if it was issued for that
/// resource, has not expired, and was granted `needed`.
pub async fn authorize(
    headers: &HeaderMap,
    resource: &ProtectedResource,
    needed: Scope,
) -> Result<AccessToken, Refusal> {
    let presented = presented(headers).ok_or(Refusal::Missing)?;

    let token = AccessToken::load(presented.to_string())
        .await
        .map_err(|_| Refusal::Invalid)?;

    if token.is_expired() || token.resource.as_deref() != Some(resource.url().as_str()) {
        return Err(Refusal::Invalid);
    }

    let granted = scope::parse(&token.scope).map_err(|_| Refusal::Invalid)?;
    if !granted.contains(&needed) {
        return Err(Refusal::Insufficient(needed));
    }

    Ok(token)
}
