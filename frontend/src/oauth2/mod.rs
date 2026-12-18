// OAuth2 / OpenID Connect Provider Implementation

pub mod authorize;
pub mod bearer;
pub mod client;
pub mod client_document;
pub mod discovery;
pub mod grants;
pub mod redirect;
pub mod registration;
pub mod resource;
pub mod scope;
pub mod token;
pub mod types;
pub mod userinfo;

use poem::{Endpoint, EndpointExt, Route, get, middleware::Cors, post};

use crate::middleware::{authorization::AuthMiddleware, session_cookie::server_session};

/// OAuth2 routes (to be nested under /oauth2).
///
/// Only the authorize endpoint reads the logged-in user, via the session and
/// the `Authenticated` extractor, so only it has the session and auth
/// middleware (without which that extractor panics). The endpoints a client
/// calls directly accept calls from any origin, for an assistant that runs
/// in a browser.
pub fn oauth2_routes() -> Route {
    Route::new()
        .at(
            "/authorize",
            get(authorize::authorize_get)
                .post(authorize::authorize_post)
                // An agent browsing session may look at the consent page,
                // but grants nothing.
                .with(crate::agent::ReadOnly)
                .with(AuthMiddleware)
                .with(server_session()),
        )
        .at("/token", post(token::token_endpoint).with(Cors::new()))
        .at("/register", post(registration::register).with(Cors::new()))
        .at(
            "/userinfo",
            get(userinfo::userinfo_endpoint).with(Cors::new()),
        )
}

/// Well-known routes (to be nested under /.well-known at root level)
pub fn well_known_routes() -> impl Endpoint {
    Route::new()
        .at(
            "/openid-configuration",
            get(discovery::openid_configuration),
        )
        .at(
            "/oauth-authorization-server",
            get(discovery::authorization_server_metadata),
        )
        .at(
            "/oauth-protected-resource/*path",
            get(resource::protected_resource_metadata),
        )
        .at("/jwks.json", get(discovery::jwks))
}
