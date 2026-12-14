//! Dynamic client registration (RFC 7591): how an assistant's app makes
//! itself known before asking an editor for access, so that connecting one
//! needs nothing from staff.
//!
//! What registers is trusted with nothing by registering. It may ask only
//! for the scopes good at the site's protected resources, must use PKCE, and
//! is granted nothing until a person who may grant it approves. A client
//! that registers and is never approved is swept away ([`sweep_unused`]).

use anyhow::Error;
use common::{shared::db, timestring::TimeString};
use poem::{IntoResponse, Response, handler, http::StatusCode, web::Json};
use serde::Deserialize;
use serde_json::json;
use ulid::Ulid;

use super::redirect::RedirectPolicy;
use super::scope;
use super::types::{Client, ClientAuth, ClientRegistration};
use crate::peering::LoadStorePeered;

/// How long a registered client may go without any grant before it is
/// swept away.
const UNUSED_FOR: jiff::SignedDuration = jiff::SignedDuration::from_hours(24);

/// A registration request: the client metadata this provider reads.
#[derive(Debug, Deserialize)]
pub struct RegistrationRequest {
    #[serde(default)]
    redirect_uris: Vec<String>,
    client_name: Option<String>,
    client_uri: Option<String>,
    /// RFC 7591 makes `client_secret_basic` the default.
    token_endpoint_auth_method: Option<String>,
    grant_types: Option<Vec<String>>,
    response_types: Option<Vec<String>>,
    scope: Option<String>,
}

/// POST `/oauth2/register`
#[handler]
pub async fn register(Json(request): Json<RegistrationRequest>) -> Result<Response, Error> {
    let client = match client_for(request) {
        Ok(client) => client,
        Err(refusal) => return Ok(refusal.into_response()),
    };

    client.store().await?;

    let mut body = json!({
        "client_id": client.client_id,
        "client_id_issued_at": jiff::Timestamp::now().as_second(),
        "client_name": client.client_name,
        "redirect_uris": client.redirect_uris,
        "token_endpoint_auth_method": client.auth.as_ref(),
        "grant_types": ["authorization_code", "refresh_token"],
        "response_types": ["code"],
        "scope": client.allowed_scopes.join(" "),
    });
    if !client.is_public() {
        body["client_secret"] = json!(client.client_secret);
        body["client_secret_expires_at"] = json!(0);
    }
    if let Some(client_uri) = &client.client_uri {
        body["client_uri"] = json!(client_uri);
    }

    Ok((StatusCode::CREATED, Json(body)).into_response())
}

/// Why a registration was refused (RFC 7591 §3.2.2).
#[derive(Debug, PartialEq)]
struct Refusal {
    error: &'static str,
    description: String,
}

impl Refusal {
    fn metadata(description: impl Into<String>) -> Refusal {
        Refusal {
            error: "invalid_client_metadata",
            description: description.into(),
        }
    }

    fn into_response(self) -> Response {
        (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": self.error, "error_description": self.description })),
        )
            .into_response()
    }
}

/// The client a registration request describes, or why it may not register.
fn client_for(request: RegistrationRequest) -> Result<Client, Refusal> {
    if request.redirect_uris.is_empty() {
        return Err(Refusal {
            error: "invalid_redirect_uri",
            description: "at least one redirect URI is required".into(),
        });
    }
    for uri in &request.redirect_uris {
        RedirectPolicy::Native.check(uri).map_err(|e| Refusal {
            error: "invalid_redirect_uri",
            description: e.to_string(),
        })?;
    }

    let auth = match request.token_endpoint_auth_method.as_deref() {
        None | Some("client_secret_basic") => ClientAuth::SecretBasic,
        Some("client_secret_post") => ClientAuth::SecretPost,
        Some("none") => ClientAuth::Public,
        Some(other) => {
            return Err(Refusal::metadata(format!(
                "token_endpoint_auth_method {other} is not supported"
            )));
        }
    };

    if let Some(grant_types) = &request.grant_types {
        if let Some(other) = grant_types
            .iter()
            .find(|grant| !["authorization_code", "refresh_token"].contains(&grant.as_str()))
        {
            return Err(Refusal::metadata(format!(
                "grant type {other} is not supported"
            )));
        }
    }
    if let Some(response_types) = &request.response_types {
        if response_types.iter().any(|response| response != "code") {
            return Err(Refusal::metadata(
                "only the code response type is supported",
            ));
        }
    }

    let allowed_scopes = scope::for_public_clients();
    if let Some(requested) = &request.scope {
        if let Some(other) = requested
            .split_whitespace()
            .find(|scope| !allowed_scopes.iter().any(|allowed| allowed == scope))
        {
            return Err(Refusal {
                error: "invalid_client_metadata",
                description: format!("scope {other} may not be registered for"),
            });
        }
    }

    let client_secret = match auth {
        ClientAuth::Public => String::new(),
        ClientAuth::SecretPost | ClientAuth::SecretBasic => super::types::random_token(),
    };

    Ok(Client {
        client_id: Ulid::new().to_string(),
        client_secret,
        client_name: request
            .client_name
            .map(|name| name.trim().to_string())
            .filter(|name| !name.is_empty())
            .unwrap_or_else(|| "An unnamed app".to_string()),
        redirect_uris: request.redirect_uris,
        allowed_scopes,
        created: TimeString::now(),
        owner_user_id: None,
        auth,
        registration: ClientRegistration::Registered,
        client_uri: request.client_uri,
        fetched: None,
    })
}

/// Sweep away unused clients ([`sweep_unused`]) every hour, for as long as
/// the frontend runs.
pub async fn sweep_hourly() {
    let mut hourly = tokio::time::interval(std::time::Duration::from_secs(60 * 60));
    loop {
        hourly.tick().await;
        match sweep_unused().await {
            Ok(0) => {}
            Ok(removed) => tracing::info!("Removed {removed} unused OAuth clients"),
            Err(error) => tracing::error!("Could not sweep unused OAuth clients: {error:#}"),
        }
    }
}

/// Remove the clients that introduced themselves and have held no grant
/// for a day: registered (or fetched) and then never approved, or approved
/// and then disconnected. A client that comes back registers again.
///
/// Every instance sweeps its own copy of the table. The rows are the same on
/// each, so each removes the same ones, and nothing needs telling its peers.
pub async fn sweep_unused() -> Result<u64, Error> {
    let cutoff = TimeString::from(jiff::Timestamp::now() - UNUSED_FOR).to_string();
    let admin = ClientRegistration::Admin.as_ref();

    let removed = sqlx::query!(
        r#"DELETE FROM oauth2_clients
           WHERE registration != ?1
             AND COALESCE(fetched, created) < ?2
             AND NOT EXISTS (SELECT 1 FROM oauth2_authorization_codes c
                             WHERE c.client_id = oauth2_clients.client_id)
             AND NOT EXISTS (SELECT 1 FROM oauth2_access_tokens t
                             WHERE t.client_id = oauth2_clients.client_id)
             AND NOT EXISTS (SELECT 1 FROM oauth2_refresh_tokens r
                             WHERE r.client_id = oauth2_clients.client_id)"#,
        admin,
        cutoff,
    )
    .execute(db())
    .await?
    .rows_affected();

    Ok(removed)
}

#[cfg(test)]
mod tests {
    use assert2::check;
    use serde_json::{Value, json};

    use super::*;

    fn request(value: Value) -> RegistrationRequest {
        serde_json::from_value(value).unwrap()
    }

    #[test]
    fn a_public_client_registers_for_the_resource_scopes() {
        let client = client_for(request(json!({
            "client_name": "Claude",
            "redirect_uris": ["https://claude.ai/api/mcp/auth_callback"],
            "token_endpoint_auth_method": "none",
            "grant_types": ["authorization_code", "refresh_token"],
            "response_types": ["code"]
        })))
        .unwrap();

        check!(client.client_name == "Claude");
        check!(client.is_public());
        check!(client.client_secret.is_empty());
        check!(client.registration == ClientRegistration::Registered);
        check!(client.allowed_scopes == vec!["pages".to_string()]);
    }

    #[test]
    fn a_confidential_client_is_given_a_secret() {
        let client = client_for(request(json!({
            "redirect_uris": ["https://app.example/callback"],
            "token_endpoint_auth_method": "client_secret_post"
        })))
        .unwrap();

        check!(client.auth == ClientAuth::SecretPost);
        check!(client.client_secret.len() >= 32);
        check!(client.client_name == "An unnamed app");
    }

    #[test]
    fn a_registration_may_not_reach_for_more() {
        let refused = client_for(request(json!({
            "redirect_uris": ["https://app.example/callback"],
            "scope": "pages openid"
        })));
        check!(refused.unwrap_err().description.contains("openid"));

        let refused = client_for(request(json!({
            "redirect_uris": ["https://app.example/callback"],
            "grant_types": ["client_credentials"]
        })));
        check!(refused.unwrap_err().error == "invalid_client_metadata");

        let refused = client_for(request(json!({ "redirect_uris": ["javascript:alert(1)"] })));
        check!(refused.unwrap_err().error == "invalid_redirect_uri");

        let refused = client_for(request(json!({})));
        check!(refused.unwrap_err().error == "invalid_redirect_uri");
    }
}
