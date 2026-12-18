use std::{net::IpAddr, sync::Arc};

use common::message::user::UserInfo;
use common::service::log_pageview;
use jiff::{ToSpan, Zoned};
use poem::{
    Endpoint, FromRequest, IntoResponse, Middleware, Response, handler,
    http::{Method, StatusCode},
    session::Session,
    web::{Json, RealIp},
};
use serde::Deserialize;
use ulid::Ulid;

mod view_beacon;

use super::authorization::Authenticated;
use super::html::take_html_body;
use crate::request_kind::{Hit, evidence};
use common::request_kind::RequestKind;
use view_beacon::ViewBeacon;

#[derive(Debug, Clone)]
pub struct Interaction(Arc<String>);

impl<'a> FromRequest<'a> for Interaction {
    async fn from_request(
        req: &'a poem::Request,
        _body: &mut poem::RequestBody,
    ) -> poem::Result<Self> {
        Ok(req
            .extensions()
            .get::<Interaction>()
            .cloned()
            .expect("AnalyticsMiddleware must be installed to use Interaction"))
    }
}

impl AsRef<str> for Interaction {
    fn as_ref(&self) -> &str {
        self.0.as_str()
    }
}

impl From<Interaction> for String {
    fn from(value: Interaction) -> Self {
        value.0.to_string()
    }
}

#[derive(Debug, Clone)]
pub struct Device(Arc<String>);

impl<'a> FromRequest<'a> for Device {
    async fn from_request(
        req: &'a poem::Request,
        _body: &mut poem::RequestBody,
    ) -> poem::Result<Self> {
        Ok(req
            .extensions()
            .get::<Device>()
            .cloned()
            .expect("AnalyticsMiddleware must be installed to use Device"))
    }
}

impl AsRef<str> for Device {
    fn as_ref(&self) -> &str {
        self.0.as_str()
    }
}

impl From<Device> for String {
    fn from(value: Device) -> Self {
        value.0.to_string()
    }
}

/// Records views and interaction sequences
pub struct AnalyticsMiddleware;

pub struct AnalyticsMiddlewareEndpoint<E> {
    wrapped: E,
}

impl<E: Endpoint> Middleware<E> for AnalyticsMiddleware {
    type Output = AnalyticsMiddlewareEndpoint<E>;

    fn transform(&self, ep: E) -> Self::Output {
        AnalyticsMiddlewareEndpoint { wrapped: ep }
    }
}

impl<E: Endpoint> Endpoint for AnalyticsMiddlewareEndpoint<E> {
    type Output = Response;

    async fn call(&self, mut req: poem::Request) -> poem::Result<Self::Output> {
        let Some(session) = req.extensions().get::<Session>() else {
            tracing::error!("AnalyticsMiddleware: Session not found in request");
            let output = self.wrapped.call(req).await?;
            return Ok(output.into_response());
        };

        let device = session_device(session);
        let interaction = session_interaction(session);

        let page_request = PageRequest::of(&req);

        let view = if page_request == PageRequest::Viewed {
            let uri = req.uri();
            Some(PageView {
                ip_address: RealIp::from_request_without_body(&req)
                    .await
                    .ok()
                    .and_then(|RealIp(ip)| ip),
                device: device.clone(),
                interaction: interaction.clone(),
                user_id: req
                    .extensions()
                    .get::<Authenticated>()
                    .and_then(|user| user.user_id()),
                path: uri.path().to_string(),
                query: uri.query().map(str::to_string),
                referrer: req
                    .headers()
                    .get("referer")
                    .and_then(|h| h.to_str().ok())
                    .map(str::to_string),
            })
        } else {
            None
        };

        // An agent's view is not counted (crate::agent), so its page carries
        // no beacon to count it with later.
        let beacon = (page_request == PageRequest::Speculative && !common::agent::is_serving())
            .then(|| ViewBeacon::new(req.uri().path(), req.uri().query().unwrap_or_default()));

        let extensions = req.extensions_mut();
        extensions.insert(Device(Arc::new(device)));
        extensions.insert(Interaction(Arc::new(interaction)));

        let mut response = self.wrapped.call(req).await?.into_response();

        // Only a page that was actually served counts: a redirect is counted
        // at its destination, and an error showed the visitor nothing.
        //
        // External-link clickthroughs are not captured here; a delegated
        // `sendBeacon` click handler (see static/js/pagelife.js) reports
        // them to `/-clickthrough`, which keeps links direct and keeps this
        // middleware off the response body.
        if let Some(view) = view
            && response.status().is_success()
        {
            view.record();
        }

        if let Some(beacon) = beacon
            && response.status().is_success()
            && let Some(page) = take_html_body(&mut response).await?
        {
            // A page the beacon can't be placed in is served as it is: its
            // view goes uncounted, which is better than no page at all.
            match beacon.place_in(&page) {
                Ok(Some(with_beacon)) => response.set_body(with_beacon),
                Ok(None) => response.set_body(page),
                Err(error) => {
                    tracing::error!("Placing a view beacon in {} failed: {error:#}", beacon.path);
                    response.set_body(page);
                }
            }
        }

        Ok(response)
    }
}

/// One person looking at one page.
struct PageView {
    ip_address: Option<IpAddr>,
    device: String,
    interaction: String,
    user_id: Option<Ulid>,
    path: String,
    query: Option<String>,
    referrer: Option<String>,
}

impl PageView {
    /// Sends the view to the log service off the response path. Analytics
    /// must never add latency to page rendering, and geolocation resolution
    /// does a NATS round-trip, so this is spawned fire-and-forget, still
    /// knowing whether it was an agent's view, which is not recorded.
    fn record(self) {
        common::agent::spawn(async move {
            if let Err(e) = log_pageview(
                None, // when - let it use current time
                self.ip_address
                    .unwrap_or_else(|| IpAddr::from([0, 0, 0, 0]))
                    .to_string(),
                self.device,
                self.interaction,
                self.user_id,
                self.path,
                self.referrer,
                self.query,
                None, // geolocation - let it resolve from IP
            )
            .await
            {
                tracing::warn!("Failed to log page view: {}", e);
            }
        });
    }
}

/// Body of the beacon `static/js/pagelife.js` sends when a page the browser
/// fetched speculatively is shown.
#[derive(Debug, Deserialize)]
pub struct ActivationBeacon {
    /// The page's beacon, as the page carried it.
    #[serde(flatten)]
    beacon: ViewBeacon,
    /// `document.referrer` of the page; empty when there is none.
    referrer: String,
}

/// Counts a view of a page that reached the browser through a prefetch or a
/// prerender.
///
/// Those requests are not counted when they are served, since nobody may
/// ever look at the result, and the browser makes no further request when
/// somebody does. So the page was served with a [`ViewBeacon`], which
/// `pagelife.js` posts here once the page is shown, and this records the
/// view as the middleware would have. The beacon's own request is a POST,
/// which the middleware never counts.
///
/// A beacon this site did not sign is refused. One it did sign is believed
/// only from one of the site's own pages, as orrery's view beacon is.
#[handler]
pub async fn record_activated_view(
    user: Authenticated,
    RealIp(ip_address): RealIp,
    device: Device,
    interaction: Interaction,
    hit: Hit,
    Json(ActivationBeacon { beacon, referrer }): Json<ActivationBeacon>,
) -> StatusCode {
    if !beacon.is_genuine() {
        return StatusCode::FORBIDDEN;
    }

    if hit.evidence().is_own_page_report() {
        let non_empty = |s: String| (!s.is_empty()).then_some(s);
        PageView {
            ip_address,
            device: device.into(),
            interaction: interaction.into(),
            user_id: user.user_id(),
            path: beacon.path,
            query: non_empty(beacon.query),
            referrer: non_empty(referrer),
        }
        .record();
    }

    StatusCode::NO_CONTENT
}

/// What a request for a page does about counting a view of it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PageRequest {
    /// Somebody is looking at the page: count it when it is served.
    Viewed,

    /// A browser loading the page in case it's wanted: the page carries a
    /// [`ViewBeacon`], which counts the view if and when it is shown.
    Speculative,

    /// Nobody is looking at a page: a crawler, a script, a background fetch
    /// from a page that is already open, a form submission.
    Unseen,
}

impl PageRequest {
    /// Which requests are somebody looking at a page is the shared rule of
    /// [`Evidence::is_page_view`](common::request_kind::Evidence::is_page_view),
    /// which orrery counts by too. Whether what a request is answered with
    /// is the page is each site's own call, and here only a GET that is not
    /// htmx is: a form's POST is answered with a redirect, and an htmx
    /// request swaps a fragment into a page that has already been counted.
    /// Browsers that send `Sec-Fetch-Dest` mark that one `empty` anyway, but
    /// older ones send nothing.
    fn of(req: &poem::Request) -> Self {
        if req.method() != Method::GET || req.headers().contains_key("HX-Request") {
            return PageRequest::Unseen;
        }

        let evidence = evidence(req);

        if !evidence.is_for_a_page() {
            return PageRequest::Unseen;
        }

        match evidence.kind() {
            RequestKind::Click => PageRequest::Viewed,
            RequestKind::Prefetch => PageRequest::Speculative,
            RequestKind::Probe | RequestKind::Embed | RequestKind::Automated => PageRequest::Unseen,
        }
    }
}

/// Ensures that the session contains a unique interaction id, and
/// returns it
#[tracing::instrument]
fn session_interaction(session: &Session) -> String {
    fn new(session: &Session) -> String {
        let interaction = Ulid::new().to_string();
        let expires = (Zoned::now().timestamp() + 1.hour()).to_string();
        session.set("interaction", (&interaction, &expires));
        interaction
    }

    if let Some((interaction, expires)) = session.get::<(String, String)>("interaction") {
        let Ok(expires) = expires.parse() else {
            return new(session);
        };

        let now = Zoned::now().timestamp();

        if now > expires {
            return new(session);
        }

        session.set("interaction", (&interaction, (now + 1.hour()).to_string()));
        interaction
    } else {
        new(session)
    }
}

/// Ensures that the session contains a unique device id, and
/// returns it
#[tracing::instrument]
fn session_device(session: &Session) -> String {
    if let Some(device) = session.get::<String>("device") {
        device
    } else {
        let device = Ulid::new().to_string();
        session.set("device", &device);
        device
    }
}

#[cfg(test)]
mod tests {
    use assert2::check;
    use poem::{Request, http::Method};

    use super::PageRequest;

    fn is_page_request(req: &Request) -> bool {
        PageRequest::of(req) == PageRequest::Viewed
    }

    const DESKTOP_CHROME: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 \
         (KHTML, like Gecko) Chrome/130.0.0.0 Safari/537.36";
    const IOS_APP_WEB_VIEW: &str = "Mozilla/5.0 (iPhone; CPU iPhone OS 17_5 like Mac OS X) \
         AppleWebKit/605.1.15 (KHTML, like Gecko) Mobile/15E148";
    const GOOGLEBOT_SMARTPHONE: &str = "Mozilla/5.0 (Linux; Android 6.0.1; Nexus 5X Build/MMB29P) \
         AppleWebKit/537.36 (KHTML, like Gecko) Chrome/130.0.0.0 Mobile Safari/537.36 \
         (compatible; Googlebot/2.1; +http://www.google.com/bot.html)";

    fn navigation(user_agent: &str) -> poem::RequestBuilder {
        Request::builder()
            .method(Method::GET)
            .uri_str("/projects/example")
            .header("User-Agent", user_agent)
    }

    #[test]
    fn a_browser_navigation_is_a_page_request() {
        check!(is_page_request(&navigation(DESKTOP_CHROME).finish()));
        check!(is_page_request(
            &navigation(DESKTOP_CHROME)
                .header("Sec-Fetch-Dest", "document")
                .finish()
        ));
        check!(is_page_request(
            &navigation(DESKTOP_CHROME)
                .header("Sec-Fetch-Dest", "iframe")
                .finish()
        ));
    }

    /// An app's web view names no browser in its user agent, and is somebody
    /// looking all the same.
    #[test]
    fn a_navigation_in_an_apps_web_view_is_a_page_request() {
        check!(is_page_request(
            &navigation(IOS_APP_WEB_VIEW)
                .header("Sec-Fetch-Dest", "document")
                .finish()
        ));
    }

    #[test]
    fn a_crawler_navigation_is_not_a_page_request() {
        check!(!is_page_request(&navigation(GOOGLEBOT_SMARTPHONE).finish()));
        check!(!is_page_request(&navigation("curl/8.10.1").finish()));
        check!(!is_page_request(&navigation("").finish()));
    }

    #[test]
    fn a_background_fetch_is_not_a_page_request() {
        check!(!is_page_request(
            &navigation(DESKTOP_CHROME)
                .header("HX-Request", "true")
                .finish()
        ));
        check!(!is_page_request(
            &navigation(DESKTOP_CHROME)
                .header("Sec-Fetch-Dest", "empty")
                .finish()
        ));
    }

    /// A prefetch is put off until the page is shown, whichever header
    /// says it is one.
    #[test]
    fn a_prefetch_of_a_page_is_speculative() {
        for (name, value) in [
            ("Sec-Purpose", "prefetch;prerender"),
            ("Purpose", "prefetch"),
            ("X-Moz", "prefetch"),
        ] {
            let req = navigation(DESKTOP_CHROME)
                .header("Sec-Fetch-Dest", "document")
                .header(name, value)
                .finish();
            check!(PageRequest::of(&req) == PageRequest::Speculative, "{name}");
        }
    }

    /// Only a page gets a beacon: a prefetched script or image never shows.
    #[test]
    fn a_prefetch_of_anything_else_is_unseen() {
        let req = navigation(DESKTOP_CHROME)
            .header("Sec-Fetch-Dest", "script")
            .header("Sec-Purpose", "prefetch")
            .finish();

        check!(PageRequest::of(&req) == PageRequest::Unseen);
    }

    #[test]
    fn an_htmx_prefetch_is_unseen() {
        let req = navigation(DESKTOP_CHROME)
            .header("HX-Request", "true")
            .header("Sec-Purpose", "prefetch")
            .finish();

        check!(PageRequest::of(&req) == PageRequest::Unseen);
    }

    #[test]
    fn only_get_is_a_page_request() {
        for method in [Method::POST, Method::HEAD] {
            let req = Request::builder()
                .method(method)
                .uri_str("/projects/example")
                .header("User-Agent", DESKTOP_CHROME)
                .header("Sec-Fetch-Dest", "document")
                .finish();
            check!(!is_page_request(&req));
        }
    }
}
