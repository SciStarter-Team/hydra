//! What search engines are told about each page: whether to index it, and
//! the address to index it under.
//!
//! [`Indexing`] is the only writer of either. It puts one [`Directive`] in
//! both the `X-Robots-Tag` or `Link` header and the page's `<head>`, so the
//! two cannot disagree. A page with something to say about itself says it by
//! [declaring](Directive::declare) a directive on its response, never in its
//! markup.
//!
//! The policy, which orrery's `src/indexing.rs` shares from its first rule
//! on, decides in order:
//!
//! 0. By server. Until cutover hydra is a copy of scistarter.org, and a
//!    server that is not the [primary](common::primary) is no site to index:
//!    everything it answers is `noindex`, with no canonical address. Crawlers
//!    may still fetch it, which is how they learn to drop what they indexed.
//!    What is served outside the pages this middleware wraps, such as static
//!    files and uploads, is covered by [`until_cutover`].
//! 1. By address. A [search](SEARCHES), meaning the project finder, the
//!    event finder or the login page asked with a query, is no page to
//!    index: it is `noindex`, with no canonical address. The bare page is
//!    indexed like any other.
//! 2. By the page's own declaration: a canonical address of its choosing,
//!    such as a badge award's naming its badge's page, or `noindex`.
//! 3. Otherwise, a page is canonical at its own path on [`DOMAIN`], without
//!    its query, at whatever host it was asked for.
//!
//! A directive is given only with a `200` answer to a `GET` or `HEAD`, and
//! the last rule gives one only to HTML. A declaration on anything else,
//! such as a page's Markdown, is given as the header alone.

use std::sync::LazyLock;

use common::primary::is_primary;
use poem::{
    Endpoint, IntoResponse, Middleware, Request, Response,
    http::{HeaderMap, HeaderValue, Method, StatusCode, header},
    middleware::SetHeader,
};
use url::Url;

use crate::middleware::html::{append_to_head, escape, take_html_body};

const DOMAIN: &str = env!("DOMAIN");

static SITE: LazyLock<Url> =
    LazyLock::new(|| Url::parse(&format!("https://{DOMAIN}/")).expect("DOMAIN is not a host name"));

/// The pages whose query makes them a search or a detour rather than the
/// page: the finders, with what was searched for, and the login page, with
/// where to go after it.
const SEARCHES: [&str; 3] = [
    crate::search::projects::PATH,
    crate::search::events::PATH,
    crate::auth::LOGIN_PATH,
];

/// The canonical URL of the page at `path`: on [`DOMAIN`], percent-encoded
/// as a URL requires.
pub fn canonical_url(path: &str) -> Url {
    let mut url = SITE.clone();
    url.set_path(path);
    url
}

/// What search engines are told about a page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Directive {
    /// Index the page under this address.
    Canonical(Url),
    /// Leave the page out.
    NoIndex,
}

impl Directive {
    /// What a page that may or may not be `indexable` says of itself, when
    /// `canonical` is its address.
    pub fn of_page(indexable: bool, canonical: Url) -> Directive {
        if indexable {
            Directive::Canonical(canonical)
        } else {
            Directive::NoIndex
        }
    }

    /// Declares this directive as what `response`'s page says of itself,
    /// in place of whatever it declared before.
    pub fn declare(self, response: &mut Response) {
        response.extensions_mut().insert(self);
    }

    /// `response` with this directive declared on it.
    pub fn declared_on(self, mut response: Response) -> Response {
        self.declare(&mut response);
        response
    }

    /// The directive for a `200` answer at `path`, asked with `query`, when
    /// the page declared `declared`, from a server that is or is not the
    /// `primary`.
    fn resolve(
        primary: bool,
        path: &str,
        query: Option<&str>,
        declared: Option<Directive>,
        is_html: bool,
    ) -> Option<Directive> {
        if !primary || is_search(path, query) {
            return Some(Directive::NoIndex);
        }

        declared.or_else(|| is_html.then(|| Directive::Canonical(canonical_url(path))))
    }

    /// The header that gives this directive. A `Link` is added beside any
    /// other link the response gives.
    fn write_header(&self, headers: &mut HeaderMap) {
        match self {
            Directive::NoIndex => {
                headers.insert("X-Robots-Tag", HeaderValue::from_static("noindex"));
            }
            Directive::Canonical(url) => {
                // A URL is printable ASCII, which any header value may be.
                match HeaderValue::from_str(&format!("<{url}>; rel=\"canonical\"")) {
                    Ok(value) => {
                        headers.append(header::LINK, value);
                    }
                    Err(error) => tracing::error!("Canonical address {url} not sent: {error}"),
                }
            }
        }
    }

    /// The element that gives this directive in a page's `<head>`.
    fn tag(&self) -> String {
        match self {
            Directive::NoIndex => String::from(r#"<meta name="robots" content="noindex">"#),
            Directive::Canonical(url) => {
                format!(r#"<link rel="canonical" href="{}">"#, escape(url.as_str()))
            }
        }
    }
}

/// Whether `path` asked with `query` is a search, by the first rule.
fn is_search(path: &str, query: Option<&str>) -> bool {
    query.is_some_and(|query| !query.is_empty()) && SEARCHES.contains(&path)
}

/// Until cutover, the `X-Robots-Tag` for whatever a server that is not the
/// primary answers outside the pages [`Indexing`] wraps: the first rule, for
/// files rather than pages.
pub fn until_cutover() -> SetHeader {
    SetHeader::new().overriding("X-Robots-Tag", "noindex")
}

/// Gives each page what search engines are told about it; see the module.
pub struct Indexing {
    /// Whether this server is the primary, and so the site to index.
    primary: bool,
}

impl Indexing {
    /// The policy as this server applies it.
    pub fn for_this_server() -> Indexing {
        Indexing {
            primary: is_primary(),
        }
    }
}

pub struct IndexingEndpoint<E> {
    wrapped: E,
    primary: bool,
}

impl<E: Endpoint> Middleware<E> for Indexing {
    type Output = IndexingEndpoint<E>;

    fn transform(&self, ep: E) -> Self::Output {
        IndexingEndpoint {
            wrapped: ep,
            primary: self.primary,
        }
    }
}

impl<E: Endpoint> Endpoint for IndexingEndpoint<E> {
    type Output = Response;

    async fn call(&self, req: Request) -> poem::Result<Self::Output> {
        let read = matches!(*req.method(), Method::GET | Method::HEAD);
        let path = req.uri().path().to_owned();
        let query = req.uri().query().map(str::to_owned);

        let mut response = self.wrapped.call(req).await?.into_response();
        let declared = response.extensions_mut().remove::<Directive>();

        if !read || response.status() != StatusCode::OK {
            return Ok(response);
        }

        let is_html = response
            .content_type()
            .is_some_and(|content_type| content_type.starts_with("text/html"));
        let Some(directive) =
            Directive::resolve(self.primary, &path, query.as_deref(), declared, is_html)
        else {
            return Ok(response);
        };

        directive.write_header(response.headers_mut());

        if let Some(page) = take_html_body(&mut response).await? {
            // A page the tag can't be placed in still has the header, which
            // says the same.
            match append_to_head(&page, &directive.tag()) {
                Ok(Some(tagged)) => response.set_body(tagged),
                Ok(None) => response.set_body(page),
                Err(error) => {
                    tracing::error!("Placing the indexing tag in {path} failed: {error:#}");
                    response.set_body(page);
                }
            }
        }

        Ok(response)
    }
}

#[cfg(test)]
mod tests {
    use assert2::check;
    use poem::{
        EndpointExt, Route, get, handler,
        test::{TestClient, TestResponse},
        web::Html,
    };

    use super::*;

    const PAGE: &str =
        "<!doctype html><html><head><title>A page</title></head><body></body></html>";

    fn url(path: &str) -> Url {
        Url::parse(&format!("https://{DOMAIN}{path}")).unwrap()
    }

    #[handler]
    fn page() -> Html<&'static str> {
        Html(PAGE)
    }

    #[handler]
    fn fragment() -> Html<&'static str> {
        Html("<div>part of a page</div>")
    }

    #[handler]
    fn award() -> Response {
        Directive::Canonical(url("/badges/example")).declared_on(Html(PAGE).into_response())
    }

    #[handler]
    fn draft() -> Response {
        Directive::NoIndex.declared_on(Html(PAGE).into_response())
    }

    #[handler]
    fn markdown() -> Response {
        let response = Response::builder()
            .content_type("text/markdown; charset=utf-8")
            .body("# A page");
        Directive::Canonical(url("/a-page")).declared_on(response)
    }

    #[handler]
    fn data() -> &'static str {
        "not a page"
    }

    #[handler]
    fn linked() -> Response {
        Html(PAGE)
            .with_header(header::LINK, "</a-page.md>; rel=\"alternate\"")
            .into_response()
    }

    #[handler]
    fn absent() -> StatusCode {
        StatusCode::NOT_FOUND
    }

    /// The pages of a server that is or is not the `primary`.
    fn server(primary: bool) -> TestClient<impl Endpoint> {
        TestClient::new(
            Route::new()
                .at(crate::search::projects::PATH, get(page))
                .at(crate::auth::LOGIN_PATH, get(page))
                .at("/encoded/*rest", get(page))
                .at("/a-page", get(page).post(page))
                .at("/fragment", get(fragment))
                .at("/badges/example/someone", get(award))
                .at("/draft", get(draft))
                .at("/a-page.md", get(markdown))
                .at("/data", get(data))
                .at("/linked", get(linked))
                .at("/missing", get(absent))
                .with(Indexing { primary }),
        )
    }

    /// The pages of the site, after cutover.
    fn client() -> TestClient<impl Endpoint> {
        server(true)
    }

    fn links(response: &TestResponse) -> Vec<String> {
        response
            .0
            .headers()
            .get_all(header::LINK)
            .iter()
            .map(|value| value.to_str().unwrap().to_owned())
            .collect()
    }

    fn robots(response: &TestResponse) -> Option<String> {
        response
            .0
            .headers()
            .get("X-Robots-Tag")
            .map(|value| value.to_str().unwrap().to_owned())
    }

    fn canonical_link(path: &str) -> String {
        format!("<{}>; rel=\"canonical\"", url(path))
    }

    #[tokio::test]
    async fn before_cutover_nothing_is_indexed() {
        for path in ["/a-page", "/badges/example/someone", "/a-page.md", "/data"] {
            let response = server(false).get(path).send().await;

            check!(robots(&response) == Some(String::from("noindex")), "{path}");
            check!(links(&response).is_empty(), "{path}");
        }

        let response = server(false).get("/a-page").send().await;
        let body = response.0.into_body().into_string().await.unwrap();
        check!(body.contains(r#"<meta name="robots" content="noindex"></head>"#));
        check!(!body.contains("canonical"));
    }

    #[test]
    fn a_search_is_only_a_search_with_a_query() {
        check!(is_search("/finder", Some("topics=ocean")));
        check!(is_search("/events", Some("near=Boston")));
        check!(is_search("/login", Some("next=/dashboard")));
        check!(!is_search("/finder", None));
        check!(!is_search("/finder", Some("")));
        check!(!is_search("/projects/example", Some("utm_source=mail")));
    }

    #[test]
    fn a_canonical_url_is_on_the_canonical_host_and_encoded() {
        check!(canonical_url("/a page").as_str() == format!("https://{DOMAIN}/a%20page"));
        check!(
            Directive::Canonical(canonical_url("/a\"b")).tag()
                == format!(r#"<link rel="canonical" href="https://{DOMAIN}/a%22b">"#)
        );
    }

    #[tokio::test]
    async fn a_page_is_canonical_at_its_own_path_without_its_query() {
        let response = client()
            .get("/a-page")
            .query("utm_source", &"mail")
            .send()
            .await;

        response.assert_status_is_ok();
        check!(links(&response) == vec![canonical_link("/a-page")]);
        check!(robots(&response) == None);
        let body = response.0.into_body().into_string().await.unwrap();
        let tag = format!(r#"<link rel="canonical" href="{}">"#, url("/a-page"));
        check!(body.find(&tag).unwrap() < body.find("</head>").unwrap());
    }

    #[tokio::test]
    async fn a_search_is_noindex_with_no_canonical() {
        for path in [crate::search::projects::PATH, crate::auth::LOGIN_PATH] {
            let response = client().get(path).query("q", &"frogs").send().await;

            check!(robots(&response) == Some(String::from("noindex")));
            check!(links(&response).is_empty());
            let body = response.0.into_body().into_string().await.unwrap();
            check!(body.contains(r#"<meta name="robots" content="noindex"></head>"#));
            check!(!body.contains("canonical"));
        }
    }

    #[tokio::test]
    async fn a_bare_finder_is_indexed() {
        let response = client().get(crate::search::projects::PATH).send().await;

        check!(links(&response) == vec![canonical_link(crate::search::projects::PATH)]);
        check!(robots(&response) == None);
    }

    #[tokio::test]
    async fn a_page_names_its_own_canonical() {
        let response = client().get("/badges/example/someone").send().await;

        check!(links(&response) == vec![canonical_link("/badges/example")]);
        let body = response.0.into_body().into_string().await.unwrap();
        check!(body.contains(&format!(
            r#"<link rel="canonical" href="{}">"#,
            url("/badges/example")
        )));
        check!(body.matches("canonical").count() == 1);
    }

    #[tokio::test]
    async fn a_page_keeps_itself_out() {
        let response = client().get("/draft").send().await;

        check!(robots(&response) == Some(String::from("noindex")));
        check!(links(&response).is_empty());
    }

    #[tokio::test]
    async fn markdown_gives_its_declaration_as_a_header() {
        let response = client().get("/a-page.md").send().await;

        check!(links(&response) == vec![canonical_link("/a-page")]);
        let body = response.0.into_body().into_string().await.unwrap();
        check!(body == "# A page");
    }

    #[tokio::test]
    async fn what_is_not_a_page_is_told_nothing() {
        let response = client().get("/data").send().await;

        check!(links(&response).is_empty());
        check!(robots(&response) == None);
    }

    #[tokio::test]
    async fn a_fragment_gets_the_header_alone() {
        let response = client().get("/fragment").send().await;

        check!(links(&response) == vec![canonical_link("/fragment")]);
        let body = response.0.into_body().into_string().await.unwrap();
        check!(body == "<div>part of a page</div>");
    }

    #[tokio::test]
    async fn the_canonical_link_joins_the_pages_other_links() {
        let response = client().get("/linked").send().await;

        check!(
            links(&response)
                == vec![
                    String::from("</a-page.md>; rel=\"alternate\""),
                    canonical_link("/linked"),
                ]
        );
    }

    #[tokio::test]
    async fn only_a_read_answered_ok_is_told_anything() {
        let posted = client().post("/a-page").send().await;
        check!(links(&posted).is_empty());

        let missing = client().get("/missing").send().await;
        check!(links(&missing).is_empty());
        check!(robots(&missing) == None);
    }

    #[tokio::test]
    async fn a_path_is_encoded_in_its_canonical_address() {
        let response = client().get("/encoded/a%20page").send().await;

        check!(links(&response) == vec![canonical_link("/encoded/a%20page")]);
    }
}
