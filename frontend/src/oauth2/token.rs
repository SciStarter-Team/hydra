// OAuth2 Token Endpoint

use crate::oauth2::client_document;
use crate::oauth2::types::{AccessToken, AuthorizationCode, Client, RefreshToken};
use crate::peering::LoadStorePeered;
use anyhow::Error;
use poem::{IntoResponse, Response, handler, http::HeaderMap, web::Form};
use serde::{Deserialize, Serialize};

#[derive(Debug, Deserialize)]
pub struct TokenRequest {
    grant_type: String,
    code: Option<String>,
    redirect_uri: Option<String>,
    /// Absent when the client authenticates with HTTP Basic.
    client_id: Option<String>,
    client_secret: Option<String>,
    code_verifier: Option<String>,
    refresh_token: Option<String>,
    /// The resource the token is wanted for (RFC 8707); if given, it must be
    /// the one the grant is bound to.
    resource: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct TokenResponse {
    access_token: String,
    token_type: String,
    expires_in: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    refresh_token: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    id_token: Option<String>,
    scope: String,
}

#[derive(Debug, Serialize)]
pub struct TokenErrorResponse {
    error: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    error_description: Option<String>,
}

/// POST /oauth2/token
/// Exchanges authorization code for access token
#[handler]
pub async fn token_endpoint(
    headers: &HeaderMap,
    Form(req): Form<TokenRequest>,
) -> Result<Response, Error> {
    let client = match authenticate_client(headers, &req).await {
        Ok(client) => client,
        Err(refusal) => return Ok(refusal),
    };

    let response = match req.grant_type.as_str() {
        "authorization_code" => handle_authorization_code_grant(client, req).await?,
        "refresh_token" => handle_refresh_token_grant(client, req).await?,
        _ => error_response("unsupported_grant_type", None),
    };

    // Tokens must never be cached (RFC 6749 §5.1).
    Ok(response
        .with_header("Cache-Control", "no-store")
        .into_response())
}

/// The client a token request comes from, once it has proved who it is: a
/// confidential client by its secret, in the body or as HTTP Basic
/// credentials, and a public client not at all here, since its proof is the
/// PKCE verifier checked against its code.
async fn authenticate_client(headers: &HeaderMap, req: &TokenRequest) -> Result<Client, Response> {
    let (client_id, secret) = match basic_credentials(headers) {
        Some((id, secret)) => (id, Some(secret)),
        None => (
            req.client_id
                .clone()
                .ok_or_else(|| error_response("invalid_request", Some("Missing client_id")))?,
            req.client_secret.clone(),
        ),
    };

    let client = client_document::resolve(&client_id)
        .await
        .map_err(|_| error_response("invalid_client", Some("Unknown client_id")))?;

    if client.is_public() {
        return Ok(client);
    }

    match secret {
        Some(secret) if client.verify_secret(&secret) => Ok(client),
        Some(_) => Err(error_response(
            "invalid_client",
            Some("Invalid client_secret"),
        )),
        None => Err(error_response(
            "invalid_client",
            Some("Missing client_secret"),
        )),
    }
}

/// The client id and secret of an `Authorization: Basic` header, each
/// form-urlencoded as RFC 6749 §2.3.1 has them.
fn basic_credentials(headers: &HeaderMap) -> Option<(String, String)> {
    use base64::engine::Engine;
    use base64::engine::general_purpose::STANDARD;

    let encoded = headers
        .get("authorization")?
        .to_str()
        .ok()?
        .strip_prefix("Basic ")?;
    let decoded = String::from_utf8(STANDARD.decode(encoded.trim()).ok()?).ok()?;
    let (id, secret) = decoded.split_once(':')?;

    let decode = |part: &str| {
        urlencoding::decode(&part.replace('+', " "))
            .ok()
            .map(|part| part.into_owned())
    };

    Some((decode(id)?, decode(secret)?))
}

/// Whether a token request's `resource`, if it names one, is the one the
/// grant is bound to.
fn resource_matches(requested: Option<&str>, bound: Option<&str>) -> bool {
    match requested {
        None => true,
        Some(requested) => {
            bound.map(|bound| bound.trim_end_matches('/')) == Some(requested.trim_end_matches('/'))
        }
    }
}

async fn handle_authorization_code_grant(
    client: Client,
    req: TokenRequest,
) -> Result<Response, Error> {
    // Validate required parameters
    let code = match req.code {
        Some(c) => c,
        None => {
            return Ok(error_response(
                "invalid_request",
                Some("Missing code parameter"),
            ));
        }
    };

    let redirect_uri = match req.redirect_uri {
        Some(uri) => uri,
        None => {
            return Ok(error_response(
                "invalid_request",
                Some("Missing redirect_uri parameter"),
            ));
        }
    };

    // Load authorization code
    let auth_code = match AuthorizationCode::load(code.clone()).await {
        Ok(ac) => ac,
        Err(_) => {
            return Ok(error_response(
                "invalid_grant",
                Some("Invalid or expired authorization code"),
            ));
        }
    };

    // Validate authorization code
    if auth_code.client_id != client.client_id {
        return Ok(error_response(
            "invalid_grant",
            Some("Code was issued to different client"),
        ));
    }

    if auth_code.redirect_uri != redirect_uri {
        return Ok(error_response(
            "invalid_grant",
            Some("redirect_uri mismatch"),
        ));
    }

    if !resource_matches(req.resource.as_deref(), auth_code.resource.as_deref()) {
        return Ok(error_response(
            "invalid_target",
            Some("The code was not granted for that resource"),
        ));
    }

    // Check if code has expired
    let now: jiff::Timestamp = jiff::Timestamp::now();
    let expires_at: jiff::Timestamp = auth_code
        .expires_at
        .clone()
        .try_into()
        .map_err(|e| anyhow::anyhow!("Failed to parse expires_at: {}", e))?;

    if now > expires_at {
        AuthorizationCode::delete(code.clone()).await?;
        return Ok(error_response(
            "invalid_grant",
            Some("Authorization code has expired"),
        ));
    }

    // Verify PKCE if code_challenge was used. A public client's code always
    // has one (the authorize endpoint refuses it otherwise); it is the only
    // proof that the code is its own.
    match &auth_code.code_challenge {
        Some(challenge) => {
            let verifier = match req.code_verifier {
                Some(v) => v,
                None => {
                    return Ok(error_response(
                        "invalid_request",
                        Some("code_verifier required"),
                    ));
                }
            };

            let method = auth_code
                .code_challenge_method
                .as_deref()
                .unwrap_or("plain");
            if !verify_pkce(challenge, &verifier, method) {
                return Ok(error_response(
                    "invalid_grant",
                    Some("PKCE verification failed"),
                ));
            }
        }
        None if client.is_public() => {
            return Ok(error_response(
                "invalid_grant",
                Some("A public client's code must be bound to a PKCE challenge"),
            ));
        }
        None => {}
    }

    // Generate access token
    let access_token = AccessToken::new(
        auth_code.client_id.clone(),
        auth_code.user_id.clone(),
        auth_code.scope.clone(),
        auth_code.resource.clone(),
    );

    // Generate refresh token
    let refresh_token = RefreshToken::new(&access_token);

    // Store tokens via LoadStorePeered
    access_token.store().await?;
    refresh_token.store().await?;

    // Delete one-time use authorization code
    AuthorizationCode::delete(code.clone()).await?;

    // Generate ID token if openid scope is requested
    let id_token = if auth_code
        .scope
        .split_whitespace()
        .any(|scope| scope == "openid")
    {
        Some(generate_id_token(&auth_code.user_id, &client.client_id)?)
    } else {
        None
    };

    // Calculate expires_in
    let access_expires_at: jiff::Timestamp = access_token.expires_at.clone().try_into()?;
    let expires_in = (access_expires_at - now).total(jiff::Unit::Second)? as i64;

    let response = TokenResponse {
        access_token: access_token.token,
        token_type: "Bearer".to_string(),
        expires_in,
        refresh_token: Some(refresh_token.token),
        id_token,
        scope: auth_code.scope,
    };

    Ok(poem::web::Json(response).into_response())
}

async fn handle_refresh_token_grant(client: Client, req: TokenRequest) -> Result<Response, Error> {
    // Validate required parameters
    let refresh_token_str = match req.refresh_token {
        Some(t) => t,
        None => {
            return Ok(error_response(
                "invalid_request",
                Some("Missing refresh_token parameter"),
            ));
        }
    };

    // Load refresh token
    let old_refresh = match RefreshToken::load(refresh_token_str.clone()).await {
        Ok(rt) => rt,
        Err(_) => {
            return Ok(error_response(
                "invalid_grant",
                Some("Invalid refresh token"),
            ));
        }
    };

    // Validate refresh token
    if old_refresh.client_id != client.client_id {
        return Ok(error_response(
            "invalid_grant",
            Some("Token was issued to different client"),
        ));
    }

    if !resource_matches(req.resource.as_deref(), old_refresh.resource.as_deref()) {
        return Ok(error_response(
            "invalid_target",
            Some("The grant is not for that resource"),
        ));
    }

    // Check if refresh token has expired
    let now: jiff::Timestamp = jiff::Timestamp::now();
    let expires_at: jiff::Timestamp = old_refresh
        .expires_at
        .clone()
        .try_into()
        .map_err(|e| anyhow::anyhow!("Failed to parse expires_at: {}", e))?;

    if now > expires_at {
        RefreshToken::delete(refresh_token_str.clone()).await?;
        return Ok(error_response(
            "invalid_grant",
            Some("Refresh token has expired"),
        ));
    }

    // Delete old access token
    AccessToken::delete(old_refresh.access_token.clone()).await?;

    // Generate new access token with original scope and resource from the
    // refresh token
    let access_token = AccessToken::new(
        old_refresh.client_id.clone(),
        old_refresh.user_id.clone(),
        old_refresh.scope.clone(),
        old_refresh.resource.clone(),
    );

    // Store new access token
    access_token.store().await?;

    // Rotate the refresh token: invalidate the presented token and issue a new
    // one. A stolen or replayed refresh token then fails on its next use because
    // the value has been deleted.
    RefreshToken::delete(refresh_token_str.clone()).await?;

    let mut new_refresh = RefreshToken::new(&access_token);
    // Preserve the original absolute expiry so repeated rotation cannot extend
    // the refresh token's lifetime indefinitely.
    new_refresh.expires_at = old_refresh.expires_at.clone();
    new_refresh.store().await?;

    // Calculate expires_in
    let access_expires_at: jiff::Timestamp = access_token.expires_at.clone().try_into()?;
    let expires_in = (access_expires_at - now).total(jiff::Unit::Second)? as i64;

    let response = TokenResponse {
        access_token: access_token.token,
        token_type: "Bearer".to_string(),
        expires_in,
        refresh_token: Some(new_refresh.token),
        id_token: None,
        scope: old_refresh.scope,
    };

    Ok(poem::web::Json(response).into_response())
}

fn verify_pkce(challenge: &str, verifier: &str, method: &str) -> bool {
    // RFC 7636 Section 4.1: code_verifier must be 43-128 characters
    if verifier.len() < 43 || verifier.len() > 128 {
        return false;
    }

    match method {
        "plain" => challenge == verifier,
        "S256" => {
            use base64::engine::Engine;
            use base64::engine::general_purpose::URL_SAFE_NO_PAD;
            use sha2::{Digest, Sha256};

            let hash = Sha256::digest(verifier.as_bytes());
            let computed_challenge = URL_SAFE_NO_PAD.encode(&hash);
            challenge == computed_challenge
        }
        _ => false,
    }
}

fn generate_id_token(user_id: &str, client_id: &str) -> Result<String, Error> {
    use jsonwebtoken::{Algorithm, EncodingKey, Header, encode};
    use serde::Serialize;

    #[derive(Serialize)]
    struct IdTokenClaims {
        iss: String,
        sub: String,
        aud: String,
        exp: i64,
        iat: i64,
    }

    let now = jiff::Timestamp::now();
    let exp = now.checked_add(jiff::ToSpan::hours(1))?;

    let claims = IdTokenClaims {
        iss: super::resource::issuer(),
        sub: user_id.to_string(),
        aud: client_id.to_string(),
        exp: exp.as_second(),
        iat: now.as_second(),
    };

    // Use RSA private key for signing
    use rsa::RsaPrivateKey;
    use rsa::pkcs1::{DecodeRsaPrivateKey, EncodeRsaPrivateKey};

    let pem = env!("OIDC_RSA_PRIVATE_KEY");
    let private_key = RsaPrivateKey::from_pkcs1_pem(pem)?;
    let der = private_key.to_pkcs1_der()?;

    let mut header = Header::new(Algorithm::RS256);
    header.kid = Some("scistarter-oidc-key".to_string());

    let token = encode(&header, &claims, &EncodingKey::from_rsa_der(der.as_bytes()))?;

    Ok(token)
}

fn error_response(error: &str, description: Option<&str>) -> Response {
    use poem::http::StatusCode;

    // OAuth2 spec: invalid_client should return 401 Unauthorized
    let status = match error {
        "invalid_client" => StatusCode::UNAUTHORIZED,
        _ => StatusCode::BAD_REQUEST,
    };

    let err = TokenErrorResponse {
        error: error.to_string(),
        error_description: description.map(|s| s.to_string()),
    };

    let mut response = poem::web::Json(err).with_status(status).into_response();

    // Add WWW-Authenticate header for 401 responses per OAuth2 spec
    if status == StatusCode::UNAUTHORIZED {
        response.headers_mut().insert(
            "WWW-Authenticate",
            "Basic realm=\"OAuth2 Client Authentication\""
                .parse()
                .unwrap(),
        );
    }

    response
}

#[cfg(test)]
mod tests {
    use assert2::check;
    use poem::http::HeaderValue;

    use super::*;

    #[test]
    fn basic_credentials_are_decoded_as_rfc_6749_has_them() {
        use base64::engine::Engine;
        use base64::engine::general_purpose::STANDARD;

        let mut headers = HeaderMap::new();
        let encoded = STANDARD.encode("my%20client:s%3Acret");
        headers.insert(
            "authorization",
            HeaderValue::from_str(&format!("Basic {encoded}")).unwrap(),
        );

        check!(
            basic_credentials(&headers) == Some(("my client".to_string(), "s:cret".to_string()))
        );
    }

    #[test]
    fn a_named_resource_must_be_the_bound_one() {
        check!(resource_matches(
            None,
            Some("https://x.example/-editor-mcp")
        ));
        check!(resource_matches(
            Some("https://x.example/-editor-mcp/"),
            Some("https://x.example/-editor-mcp")
        ));
        check!(!resource_matches(
            Some("https://x.example/-editor-mcp"),
            None
        ));
        check!(!resource_matches(
            Some("https://y.example/mcp"),
            Some("https://x.example/-editor-mcp")
        ));
    }
}
