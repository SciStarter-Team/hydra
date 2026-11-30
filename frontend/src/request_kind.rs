//! The frontend's side of [`common::request_kind`]: reading what a request
//! says about itself, and answering a request to a counted address by what
//! it was found to be.
//!
//! A counted address -- a go link, an external link -- logs every request
//! that reaches it, with its kind, and does whatever else following it does
//! only for a click. Orrery answers its go links the same way.

use common::request_kind::{ClassifiedRequest, Evidence, RequestKind};
use poem::{
    FromRequest, Request, RequestBody, Response,
    http::{StatusCode, header},
};

/// What `req` says about itself.
pub fn evidence(req: &Request) -> Evidence {
    let headers = req.headers();

    Evidence::of(req.method().as_str(), |name| {
        headers.get(name).map(|value| value.as_bytes())
    })
}

/// The request a handler is answering, as it was found to be.
#[derive(Debug, Clone)]
pub struct Hit(pub ClassifiedRequest);

impl Hit {
    pub fn kind(&self) -> RequestKind {
        self.0.kind
    }

    pub fn evidence(&self) -> &Evidence {
        &self.0.evidence
    }
}

impl<'a> FromRequest<'a> for Hit {
    async fn from_request(req: &'a Request, _body: &mut RequestBody) -> poem::Result<Self> {
        Ok(Hit(evidence(req).into()))
    }
}

impl From<Hit> for ClassifiedRequest {
    fn from(hit: Hit) -> Self {
        hit.0
    }
}

/// The answer to a prefetch of a counted address, once it is logged.
///
/// Nobody has followed the address yet. Refusing the speculative load means
/// the browser discards it, and when somebody does follow the address, that
/// arrives as a request of its own and is counted. `no-store` keeps the
/// refusal from standing in for that request.
pub fn refuse_prefetch() -> Response {
    Response::builder()
        .status(StatusCode::SERVICE_UNAVAILABLE)
        .header(header::CACHE_CONTROL, "no-store")
        .finish()
}

/// The answer to any other request for a counted address that redirects:
/// the redirect, kept out of every cache so that the next time somebody
/// follows the address it reaches the server and is counted.
pub fn counted_redirect(location: &str) -> Response {
    Response::builder()
        .status(StatusCode::FOUND)
        .header(header::LOCATION, location)
        .header(header::CACHE_CONTROL, "no-store")
        .finish()
}

#[cfg(test)]
mod tests {
    use assert2::check;
    use poem::{Request, http::Method};

    use super::{RequestKind, evidence, refuse_prefetch};

    #[test]
    fn header_names_are_found_whatever_their_case() {
        let req = Request::builder()
            .method(Method::GET)
            .header("SEC-PURPOSE", "prefetch")
            .header("User-Agent", "Mozilla/5.0")
            .finish();

        let found = evidence(&req);

        check!(found.purpose_header.as_deref() == Some("sec-purpose"));
        check!(found.kind() == RequestKind::Prefetch);
    }

    #[test]
    fn the_method_is_read_from_the_request() {
        let req = Request::builder()
            .method(Method::HEAD)
            .header("User-Agent", "Mozilla/5.0")
            .finish();

        check!(evidence(&req).method == "HEAD");
        check!(evidence(&req).kind() == RequestKind::Probe);
    }

    #[test]
    fn a_refused_prefetch_is_not_kept() {
        let response = refuse_prefetch();

        check!(response.status() == poem::http::StatusCode::SERVICE_UNAVAILABLE);
        check!(response.headers().get("cache-control").unwrap() == "no-store");
    }
}
