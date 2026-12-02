use poem::{FromRequest, http::HeaderMap, http::StatusCode, http::header};

/// A request from one of the site's own pages. A browser sends the session's
/// cookie for an embedding site along with that site's own requests
/// ([`super::session_cookie`]), so a handler that spends something on the
/// visitor's behalf takes this, and a request another site sent is refused.
/// Browsers say where a request came from with `Sec-Fetch-Site`, or, older
/// ones, with `Origin`; a request with neither didn't come from a browser
/// page, and carries the session only if its sender has it.
#[derive(Clone, Copy, Debug)]
pub struct SameOrigin;

impl SameOrigin {
    fn of(headers: &HeaderMap) -> bool {
        if let Some(site) = headers.get("sec-fetch-site") {
            return matches!(site.as_bytes(), b"same-origin" | b"none");
        }
        let Some(origin) = headers.get(header::ORIGIN) else {
            return true;
        };
        let origin_host = origin
            .to_str()
            .ok()
            .and_then(|origin| origin.split_once("://"))
            .map(|(_, host)| host);
        let host = headers
            .get(header::HOST)
            .and_then(|host| host.to_str().ok());
        origin_host.is_some() && origin_host == host
    }
}

impl<'a> FromRequest<'a> for SameOrigin {
    async fn from_request(
        req: &'a poem::Request,
        _body: &mut poem::RequestBody,
    ) -> poem::Result<Self> {
        if SameOrigin::of(req.headers()) {
            Ok(SameOrigin)
        } else {
            Err(poem::Error::from_string(
                "Requests from other sites are refused",
                StatusCode::FORBIDDEN,
            ))
        }
    }
}

#[cfg(test)]
mod tests {
    use assert2::check;

    use super::*;

    fn same(headers: &[(&'static str, &str)]) -> bool {
        let mut map = HeaderMap::new();
        for (name, value) in headers {
            map.insert(*name, value.parse().unwrap());
        }
        SameOrigin::of(&map)
    }

    #[test]
    fn another_sites_request_is_refused() {
        check!(same(&[]));
        check!(same(&[("sec-fetch-site", "same-origin")]));
        check!(!same(&[("sec-fetch-site", "cross-site")]));
        check!(!same(&[("sec-fetch-site", "same-site")]));
        check!(same(&[
            ("origin", "https://scistarter.org"),
            ("host", "scistarter.org")
        ]));
        check!(!same(&[
            ("origin", "https://example.org"),
            ("host", "scistarter.org")
        ]));
        check!(!same(&[("origin", "null"), ("host", "scistarter.org")]));
    }
}
