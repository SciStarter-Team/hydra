// OAuth2 Authorization Endpoint
//
// The person signed in is asked whether to let an application act for them.
// The request is checked in full ([`check`]) both when the question is shown
// and when it is answered, since the answer arrives as a fresh request whose
// fields could have been changed in between.

use std::sync::Arc;

use anyhow::Error;
use common::message::user::BasicInfo;
use poem::{
    IntoResponse, Response, handler,
    web::{Form, Query, Redirect},
};
use sailfish::TemplateOnce;
use serde::{Deserialize, Serialize};
use url::Url;

use crate::component::{Component, Head, StandardLayout};
use crate::editor::grant::ContentEditor;
use crate::middleware::authorization::Authenticated;
use crate::oauth2::client_document;
use crate::oauth2::resource::ProtectedResource;
use crate::oauth2::scope::{self, Scope};
use crate::oauth2::types::{AuthorizationCode, Client, ClientRegistration};
use crate::peering::LoadStorePeered;

/// An authorization request, as the client made it. It arrives as the query
/// of the GET that shows the consent page, and comes back as the hidden
/// fields of the form that answers it.
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct AuthorizationRequest {
    client_id: String,
    redirect_uri: String,
    response_type: String,
    scope: Option<String>,
    state: Option<String>,
    code_challenge: Option<String>,
    code_challenge_method: Option<String>,
    /// The resource the client wants a token for (RFC 8707).
    resource: Option<String>,
}

/// The consent form's answer to an [`AuthorizationRequest`].
#[derive(Debug, Deserialize)]
pub struct ConsentForm {
    #[serde(flatten)]
    request: AuthorizationRequest,
    approve: Option<String>,
}

/// A request that has passed every check: what would be granted, and to whom.
struct Checked {
    client: Client,
    scopes: Vec<Scope>,
    /// The resource the grant would be bound to.
    resource: Option<&'static ProtectedResource>,
}

impl Checked {
    fn scope(&self) -> String {
        self.scopes
            .iter()
            .map(|scope| scope.name())
            .collect::<Vec<_>>()
            .join(" ")
    }
}

/// Why a request may not be granted.
enum Problem {
    /// Told to the person on this site: the client or its redirect is not
    /// one that may be trusted with an answer, so nothing is sent back to it.
    OnSite(String),
    /// The person may not grant what was asked; told on this site, since it
    /// is theirs to act on, not the client's.
    NotAnEditor,
    /// Sent back to the client, whose redirect has been verified, as an
    /// OAuth error code.
    ToClient(&'static str),
}

/// Check `request`, from `user`, in full.
async fn check(request: &AuthorizationRequest, user: &BasicInfo) -> Result<Checked, Problem> {
    // The client and its redirect are verified BEFORE any error can be
    // reported by redirecting to that URI. Redirecting an unverified
    // redirect_uri (RFC 6749 §4.1.2.1 forbids this) turns this endpoint into
    // an open redirector.
    let client = client_document::resolve(&request.client_id)
        .await
        .map_err(|e| {
            if client_document::is_document_url(&request.client_id) {
                Problem::OnSite(format!("The app could not be identified: {e}"))
            } else {
                Problem::OnSite("The app asking is not known to SciStarter.".into())
            }
        })?;
    if !client.verify_redirect_uri(&request.redirect_uri) {
        return Err(Problem::OnSite(
            "The app asked to be answered at an address it has not registered.".into(),
        ));
    }

    // The redirect is now known to belong to the client, so protocol errors
    // may safely be delivered to it.
    if request.response_type != "code" {
        return Err(Problem::ToClient("unsupported_response_type"));
    }

    let requested = match &request.scope {
        Some(scope) if !scope.trim().is_empty() => scope.clone(),
        // A client that introduced itself is asking for what it may have;
        // one staff registered, for sign-in.
        _ if client.registration == ClientRegistration::Admin => "openid".to_string(),
        _ => client.allowed_scopes.join(" "),
    };
    if !client.verify_scope(&requested) {
        return Err(Problem::ToClient("invalid_scope"));
    }
    let scopes = scope::parse(&requested).map_err(|_| Problem::ToClient("invalid_scope"))?;

    // A public client has only PKCE to show the code is its own, and a
    // client that introduced itself is held to OAuth 2.1, so both must use
    // it, with S256.
    if client.is_public() || client.registration != ClientRegistration::Admin {
        let s256 = request.code_challenge_method.as_deref() == Some("S256");
        if request.code_challenge.as_deref().unwrap_or("").is_empty() || !s256 {
            return Err(Problem::ToClient("invalid_request"));
        }
    }

    let resource = resource_of(&scopes, request.resource.as_deref())?;

    if scopes.iter().any(Scope::needs_editor) {
        let is_editor = ContentEditor::is_editor(user.user_id)
            .await
            .map_err(|e| Problem::OnSite(format!("Your access could not be checked: {e}")))?;
        if !is_editor {
            return Err(Problem::NotAnEditor);
        }
    }

    Ok(Checked {
        client,
        scopes,
        resource,
    })
}

/// The resource a grant of `scopes` is bound to: the one named, if one is,
/// and every scope must be good there; otherwise the one the scopes are
/// good at, if they share one. A grant mixing a resource's scopes with the
/// provider's own is refused, since no one token could be used for both.
fn resource_of(
    scopes: &[Scope],
    named: Option<&str>,
) -> Result<Option<&'static ProtectedResource>, Problem> {
    let resource = match named {
        Some(url) => {
            Some(ProtectedResource::named(url).ok_or(Problem::ToClient("invalid_target"))?)
        }
        None => scopes.iter().find_map(Scope::resource),
    };

    if scopes.iter().all(|scope| scope.resource() == resource) {
        Ok(resource)
    } else {
        Err(Problem::ToClient("invalid_scope"))
    }
}

#[derive(TemplateOnce)]
#[template(path = "oauth2/consent_page.stpl.html")]
struct ConsentPage<Content: TemplateOnce> {
    head: <Head as Component>::Prepared,
    layout: <StandardLayout<Content> as Component>::Prepared,
    title: &'static str,
}

#[derive(TemplateOnce)]
#[template(path = "oauth2/consent.stpl.html")]
struct ConsentContent {
    client_name: String,
    /// Where the person is sent back to, which tells them which app this is.
    returns_to: String,
    /// What each scope lets the client do.
    abilities: Vec<&'static str>,
    /// Who is signed in, who the grant would act as.
    signed_in_as: String,
    request: AuthorizationRequest,
}

#[derive(TemplateOnce)]
#[template(path = "oauth2/refused.stpl.html")]
struct RefusedContent {
    heading: &'static str,
    message: String,
}

/// A page of the authorization flow, with `content` as its body.
async fn page<Content: TemplateOnce>(
    title: &'static str,
    content: Content,
    user: &Arc<BasicInfo>,
) -> Result<Response, Error> {
    let layout = StandardLayout::new("/oauth2/authorize", content)
        .prepare(Some(user.clone()))
        .await?;

    let html = ConsentPage {
        head: Head::default(),
        layout,
        title,
    }
    .render_once()?;

    // Nobody may frame this page and steer a click onto its buttons.
    Ok(poem::web::Html(html)
        .with_header("X-Frame-Options", "DENY")
        .with_header("Content-Security-Policy", "frame-ancestors 'none'")
        .into_response())
}

/// The response to a request with `problem`.
async fn refuse(
    problem: Problem,
    request: &AuthorizationRequest,
    user: &Arc<BasicInfo>,
) -> Result<Response, Error> {
    let (heading, message) = match problem {
        Problem::ToClient(error) => {
            return Ok(error_redirect(
                &request.redirect_uri,
                error,
                request.state.as_deref(),
            ));
        }
        Problem::OnSite(message) => ("This app can't be connected", message),
        Problem::NotAnEditor => (
            "Your account isn't set up to edit pages",
            "Connecting an assistant to SciStarter's pages needs your account to be named a \
             content editor. Ask SciStarter staff to set that up, then try connecting again."
                .to_string(),
        ),
    };

    page(heading, RefusedContent { heading, message }, user).await
}

/// GET /oauth2/authorize
/// Shows consent screen for OAuth2 authorization
#[handler]
pub async fn authorize_get(
    Query(request): Query<AuthorizationRequest>,
    Authenticated(user_info): Authenticated,
) -> Result<Response, Error> {
    let Some(user) = user_info else {
        // Sign in, then come back to this very request: every parameter is
        // kept, including the PKCE challenge and the resource, so nothing
        // the client asked for is silently dropped across the round trip.
        let inner = format!(
            "/oauth2/authorize?{}",
            serde_urlencoded::to_string(&request)?
        );
        let login_url = format!("/login?next={}", urlencoding::encode(&inner));
        return Ok(Redirect::see_other(login_url).into_response());
    };

    let checked = match check(&request, &user).await {
        Ok(checked) => checked,
        Err(problem) => return refuse(problem, &request, &user).await,
    };

    let content = ConsentContent {
        returns_to: host_of(&request.redirect_uri),
        abilities: checked.scopes.iter().map(Scope::consent).collect(),
        client_name: checked.client.client_name.clone(),
        signed_in_as: user.handle.clone(),
        request: AuthorizationRequest {
            scope: Some(checked.scope()),
            ..request
        },
    };

    page("Connect an app", content, &user).await
}

/// Where a redirect URI leads, as a person would recognize it: its host, or
/// for an app's own scheme, the scheme.
fn host_of(redirect_uri: &str) -> String {
    match Url::parse(redirect_uri) {
        Ok(url) => match url.host_str() {
            Some("127.0.0.1" | "localhost" | "[::1]") => "an app on this computer".to_string(),
            Some(host) => host.to_string(),
            None => format!("the {} app", url.scheme()),
        },
        Err(_) => redirect_uri.to_string(),
    }
}

/// POST /oauth2/authorize
/// Processes consent and issues authorization code
#[handler]
pub async fn authorize_post(
    Form(form): Form<ConsentForm>,
    Authenticated(user_info): Authenticated,
) -> Result<Response, Error> {
    let Some(user) = user_info else {
        return Ok(Redirect::see_other("/login").into_response());
    };

    let request = form.request;
    let checked = match check(&request, &user).await {
        Ok(checked) => checked,
        Err(problem) => return refuse(problem, &request, &user).await,
    };

    if form.approve.as_deref() != Some("yes") {
        return Ok(error_redirect(
            &request.redirect_uri,
            "access_denied",
            request.state.as_deref(),
        ));
    }

    let auth_code = AuthorizationCode::new(
        checked.client.client_id.clone(),
        user.user_id.to_string(),
        request.redirect_uri.clone(),
        checked.scope(),
        request.code_challenge.clone().filter(|c| !c.is_empty()),
        request
            .code_challenge_method
            .clone()
            .filter(|m| !m.is_empty()),
        checked.resource.map(ProtectedResource::url),
    );

    // Store authorization code with LoadStorePeered for distributed sync
    auth_code.store().await?;

    let mut redirect_url = request.redirect_uri.clone();
    redirect_url.push_str(if redirect_url.contains('?') { "&" } else { "?" });
    redirect_url.push_str(&format!("code={}", urlencoding::encode(&auth_code.code)));
    if let Some(state) = request.state.filter(|state| !state.is_empty()) {
        redirect_url.push_str(&format!("&state={}", urlencoding::encode(&state)));
    }
    redirect_url.push_str(&format!(
        "&iss={}",
        urlencoding::encode(&super::resource::issuer())
    ));

    Ok(Redirect::see_other(redirect_url).into_response())
}

/// Helper to redirect with OAuth2 error
fn error_redirect(redirect_uri: &str, error: &str, state: Option<&str>) -> Response {
    let mut url = redirect_uri.to_string();
    url.push_str(if url.contains('?') { "&" } else { "?" });
    url.push_str(&format!("error={}", urlencoding::encode(error)));

    if let Some(state) = state.filter(|state| !state.is_empty()) {
        url.push_str(&format!("&state={}", urlencoding::encode(state)));
    }

    Redirect::see_other(url).into_response()
}

#[cfg(test)]
mod tests {
    use assert2::check;

    use super::*;
    use crate::oauth2::resource::EDITOR_MCP;

    fn target(scopes: &[Scope], named: Option<&str>) -> Result<Option<&'static str>, &'static str> {
        match resource_of(scopes, named) {
            Ok(resource) => Ok(resource.map(|resource| resource.path)),
            Err(Problem::ToClient(error)) => Err(error),
            Err(_) => Err("not a client error"),
        }
    }

    #[test]
    fn a_pages_grant_is_bound_to_the_editor_mcp_named_or_not() {
        let url = EDITOR_MCP.url();

        check!(target(&[Scope::Pages], Some(&url)) == Ok(Some(EDITOR_MCP.path)));
        check!(target(&[Scope::Pages], None) == Ok(Some(EDITOR_MCP.path)));
    }

    #[test]
    fn sign_in_grants_are_bound_to_nothing() {
        check!(target(&[Scope::OpenId, Scope::Email], None) == Ok(None));
    }

    #[test]
    fn a_grant_may_not_straddle_resources_or_name_an_unknown_one() {
        check!(target(&[Scope::OpenId, Scope::Pages], None) == Err("invalid_scope"));
        check!(target(&[Scope::OpenId], Some(&EDITOR_MCP.url())) == Err("invalid_scope"));
        check!(
            target(&[Scope::Pages], Some("https://elsewhere.example/mcp")) == Err("invalid_target")
        );
    }

    #[test]
    fn people_are_told_where_they_return_in_their_own_terms() {
        check!(host_of("https://claude.ai/api/mcp/auth_callback") == "claude.ai");
        check!(host_of("http://127.0.0.1:33418/callback") == "an app on this computer");
        check!(host_of("cursor://anysphere.cursor-mcp/oauth") == "anysphere.cursor-mcp");
    }
}
