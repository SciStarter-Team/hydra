//! Requests this frontend makes of itself, in process.
//!
//! What a path leads to is the router's to say, and the router is built of
//! nested trees, prefixes and catch-alls that nothing else can read. So to
//! learn where a link goes, or whether a page an editor names would be shown
//! at its address or shadowed by a route, the frontend asks its own router,
//! as an anonymous visitor would, without going through the network or its
//! proxy.
//!
//! Its requests are HEAD requests, which are never counted as page views
//! ([`crate::middleware::analytics`]). They carry the one session the first
//! of them was given, so that asking does not start a new session each time.

use std::sync::{Arc, Mutex, OnceLock};

use anyhow::{Error, anyhow};
use poem::{
    Endpoint, IntoResponse, Request, Response,
    endpoint::BoxEndpoint,
    http::{Method, StatusCode, header},
};

static APP: OnceLock<Arc<BoxEndpoint<'static>>> = OnceLock::new();

/// The session cookie its requests carry, once it has been given one.
static SESSION: Mutex<Option<String>> = Mutex::new(None);

/// Marks a request asking whether a path reaches the entity catch-all.
#[derive(Clone, Copy)]
struct ReachesEntities;

/// Marks the answer of the entity catch-all to such a request.
#[derive(Clone, Copy)]
struct Reached;

/// Make `app`, the whole site as it is served, the one asked.
pub fn install(app: Arc<BoxEndpoint<'static>>) {
    let _ = APP.set(app);
}

/// The status an anonymous visitor's request for `path` is answered with.
pub async fn status(path: &str) -> Result<StatusCode, Error> {
    Ok(ask(path, false).await?.status())
}

/// Whether a request for `path` would be answered by the catch-all that
/// serves entities, rather than by a route of its own.
pub async fn reaches_entities(path: &str) -> Result<bool, Error> {
    Ok(ask(path, true)
        .await?
        .extensions()
        .get::<Reached>()
        .is_some())
}

/// The answer of the entity catch-all to a request from
/// [`reaches_entities`]: that it was reached, and nothing more.
pub fn answer_probe(req: &Request) -> Option<Response> {
    req.extensions().get::<ReachesEntities>().map(|_| {
        let mut response = StatusCode::NO_CONTENT.into_response();
        response.extensions_mut().insert(Reached);
        response
    })
}

async fn ask(path: &str, probe: bool) -> Result<Response, Error> {
    let app = APP
        .get()
        .ok_or_else(|| anyhow!("the site is not yet serving"))?;

    let mut request = Request::builder()
        .method(Method::HEAD)
        .uri_str(path)
        .header(header::HOST, env!("DOMAIN"))
        .header("X-Forwarded-Proto", "https");
    if let Some(cookie) = SESSION.lock().unwrap().clone() {
        request = request.header(header::COOKIE, cookie);
    }
    let mut request = request.finish();
    if probe {
        request.extensions_mut().insert(ReachesEntities);
    }

    let response = app.get_response(request).await;

    if let Some(cookie) = response
        .headers()
        .get(header::SET_COOKIE)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.split(';').next())
    {
        *SESSION.lock().unwrap() = Some(cookie.to_string());
    }

    Ok(response)
}
