//! The protected resources tokens are issued for (RFC 8707), and the
//! metadata that tells a client how to get a token for one (RFC 9728).
//!
//! A token is bound to the resource it was asked for: one issued for the
//! editor MCP is refused everywhere else, and a token issued for anything
//! else is refused there.

use poem::{IntoResponse, Response, handler, web::Json};
use serde_json::json;
use strum::IntoEnumIterator;

use super::scope::Scope;

/// A resource this site serves that accepts the provider's tokens.
#[derive(Debug, PartialEq, Eq)]
pub struct ProtectedResource {
    /// Its path on the site.
    pub path: &'static str,
    /// Its name, as a client may show it.
    pub name: &'static str,
}

/// The editor MCP, where content editors' assistants work on pages.
pub const EDITOR_MCP: ProtectedResource = ProtectedResource {
    path: "/-editor-mcp",
    name: "SciStarter pages",
};

/// Every protected resource.
const ALL: &[&ProtectedResource] = &[&EDITOR_MCP];

/// The issuer: the site's own origin, which every provider URL is under.
pub fn issuer() -> String {
    format!("https://{}", env!("DOMAIN"))
}

impl ProtectedResource {
    /// Its canonical URL, which identifies it as an RFC 8707 resource.
    pub fn url(&self) -> String {
        format!("{}{}", issuer(), self.path)
    }

    /// Where its protected-resource metadata is served: the well-known path
    /// with the resource's path appended (RFC 9728 §3.1).
    pub fn metadata_path(&self) -> String {
        format!("/.well-known/oauth-protected-resource{}", self.path)
    }

    /// The scopes good at it.
    pub fn scopes(&self) -> Vec<Scope> {
        Scope::iter()
            .filter(|scope| scope.resource() == Some(self))
            .collect()
    }

    /// The `WWW-Authenticate` challenge a request to it without a usable
    /// token is answered with, pointing the client at the metadata it
    /// needs. `error` is the RFC 6750 error code, if the request carried a
    /// token at all.
    pub fn challenge(&self, error: Option<&str>) -> String {
        let scope = self
            .scopes()
            .iter()
            .map(|scope| scope.name())
            .collect::<Vec<_>>()
            .join(" ");

        let mut challenge = format!(
            r#"Bearer resource_metadata="{}{}", scope="{scope}""#,
            issuer(),
            self.metadata_path()
        );
        if let Some(error) = error {
            challenge.push_str(&format!(r#", error="{error}""#));
        }

        challenge
    }

    /// The resource whose canonical URL is `url`.
    pub fn named(url: &str) -> Option<&'static ProtectedResource> {
        let url = url.trim_end_matches('/');
        ALL.iter().copied().find(|resource| resource.url() == url)
    }

    /// The resource whose metadata path is `path`.
    fn at_metadata_path(path: &str) -> Option<&'static ProtectedResource> {
        ALL.iter()
            .copied()
            .find(|resource| resource.metadata_path() == path)
    }
}

/// GET `/.well-known/oauth-protected-resource/*`: a resource's metadata.
#[handler]
pub fn protected_resource_metadata(request: &poem::Request) -> Response {
    let Some(resource) = ProtectedResource::at_metadata_path(request.original_uri().path()) else {
        return poem::http::StatusCode::NOT_FOUND.into_response();
    };

    let scopes: Vec<&str> = resource.scopes().iter().map(|scope| scope.name()).collect();

    Json(json!({
        "resource": resource.url(),
        "resource_name": resource.name,
        "authorization_servers": [issuer()],
        "scopes_supported": scopes,
        "bearer_methods_supported": ["header"],
    }))
    .with_header("Cache-Control", "public, max-age=3600")
    .with_header("Access-Control-Allow-Origin", "*")
    .into_response()
}

#[cfg(test)]
mod tests {
    use assert2::check;

    use super::*;

    #[test]
    fn a_resource_is_found_by_its_url_with_or_without_a_trailing_slash() {
        let url = EDITOR_MCP.url();

        check!(ProtectedResource::named(&url) == Some(&EDITOR_MCP));
        check!(ProtectedResource::named(&format!("{url}/")) == Some(&EDITOR_MCP));
        check!(ProtectedResource::named("https://elsewhere.example/-editor-mcp").is_none());
    }

    #[test]
    fn the_challenge_points_at_the_metadata() {
        let challenge = EDITOR_MCP.challenge(Some("invalid_token"));

        check!(challenge.contains("/.well-known/oauth-protected-resource/-editor-mcp"));
        check!(challenge.contains(r#"scope="pages""#));
        check!(challenge.contains(r#"error="invalid_token""#));
    }
}
